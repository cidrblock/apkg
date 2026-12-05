//! `apkg uninstall`: remove collections from a virtualenv or `-p`
//! directory.
//!
//! * Wheels (editable too) go through `uv pip uninstall` / `pip uninstall`
//!   by distribution name, so pip's records stay right. Their Python
//!   requirements stay installed, as with pip.
//! * Unmanaged collections, `-p` directories and `-p` links are removed
//!   from disk (a link, never the checkout it points at).
//!
//! A collection that others still depend on is refused unless `--force`
//! (or they are being removed in the same run).

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use console::style;
use serde::Serialize;

use crate::install::venv::Installer;
use crate::inventory::{Installed, Inventory, Kind, Location};
use crate::runner::CommandSpec;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Removed {
    pub fqcn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub kind: Kind,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UninstallReport {
    pub location: String,
    pub dry_run: bool,
    pub removed: Vec<Removed>,
    /// Installed collections whose dependencies `--force` left unmet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub broken: Vec<String>,
}

/// What to remove, in request order, after the dependents check.
pub fn plan<'a>(
    inv: &'a Inventory,
    fqcns: &[String],
    force: bool,
) -> Result<(Vec<&'a Installed>, Vec<String>)> {
    let mut picked: Vec<&Installed> = Vec::new();
    for f in fqcns {
        let c = inv.get(f).with_context(|| {
            format!("{f} is not installed in {}", inv.location.path().display())
        })?;
        if !picked.iter().any(|p| p.fqcn == c.fqcn) {
            picked.push(c);
        }
    }
    let mut broken = Vec::new();
    for c in &picked {
        let users: Vec<&str> = inv
            .dependents(&c.fqcn)
            .into_iter()
            .filter(|d| !picked.iter().any(|p| p.fqcn == d.fqcn))
            .map(|d| d.fqcn.as_str())
            .collect();
        if users.is_empty() {
            continue;
        }
        if !force {
            bail!(
                "{} is needed by {}; uninstall those too, or pass --force",
                c.fqcn,
                users.join(", ")
            );
        }
        for u in users {
            if !broken.iter().any(|b| b == u) {
                broken.push(u.to_owned());
            }
        }
    }
    broken.sort();
    Ok((picked, broken))
}

pub fn run(
    inv: &Inventory,
    fqcns: &[String],
    force: bool,
    dry_run: bool,
    installer: &Installer,
) -> Result<UninstallReport> {
    let (picked, broken) = plan(inv, fqcns, force)?;
    let mut report = UninstallReport {
        location: inv.location.path().display().to_string(),
        dry_run,
        broken,
        ..UninstallReport::default()
    };
    let dists: Vec<String> = picked
        .iter()
        .filter_map(|c| c.distribution.clone())
        .collect();
    if !dry_run {
        if let (Location::Venv(venv), false) = (&inv.location, dists.is_empty()) {
            let step = crate::ui::step(format!("Uninstalling {}", dists.join(", ")));
            command(installer, &crate::install::venv::python(venv), &dists).run()?;
            step.done_with(installer.name());
        }
        for c in &picked {
            if c.distribution.is_none() {
                remove_path(&c.path)?;
            }
            if let (Location::Venv(venv), Kind::Editable) = (&inv.location, c.kind) {
                // The symlink tree `install -e` may have made for the .pth.
                let tree = venv.join("apkg-editable").join(&c.fqcn);
                if std::fs::symlink_metadata(&tree).is_ok() {
                    std::fs::remove_dir_all(&tree)
                        .with_context(|| format!("removing {}", tree.display()))?;
                }
            }
        }
    }
    report.removed = picked
        .iter()
        .map(|c| Removed {
            fqcn: c.fqcn.clone(),
            version: c.version.clone(),
            kind: c.kind,
            path: c.path.clone(),
        })
        .collect();
    Ok(report)
}

/// `uv pip uninstall` / `pip uninstall -y` of `dists`.
pub fn command(installer: &Installer, python: &Path, dists: &[String]) -> CommandSpec {
    let py = python.display().to_string();
    let cmd = match installer {
        Installer::Uv(uv) => CommandSpec::new(uv.display().to_string())
            .args(["pip", "uninstall", "--python"])
            .arg(py),
        Installer::Pip => CommandSpec::new(py).args(["-m", "pip", "uninstall", "-y"]),
    };
    cmd.args(dists.iter().cloned())
}

/// Remove a collection directory, or just the link when it is one; then
/// its namespace directory if that is left empty.
fn remove_path(path: &Path) -> Result<()> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if meta.file_type().is_symlink() {
        std::fs::remove_file(path)
    } else {
        std::fs::remove_dir_all(path)
    }
    .with_context(|| format!("removing {}", path.display()))?;
    if let Some(ns) = path.parent() {
        // Fails (and is left) unless empty.
        let _ = std::fs::remove_dir(ns);
    }
    Ok(())
}

impl fmt::Display for UninstallReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = if self.dry_run {
            "Would remove"
        } else {
            "Removed"
        };
        for r in &self.removed {
            let v = r
                .version
                .as_deref()
                .map(|v| format!(" {v}"))
                .unwrap_or_default();
            let how = match r.kind {
                Kind::Editable => format!(
                    " (editable; checkout {} left as is)",
                    std::fs::canonicalize(&r.path)
                        .unwrap_or_else(|_| r.path.clone())
                        .display()
                ),
                Kind::Link => " (link; the checkout is left as is)".to_owned(),
                Kind::Unmanaged => " (unmanaged)".to_owned(),
                _ => String::new(),
            };
            writeln!(
                f,
                "{} {verb} {}{v}{}",
                style("✔").for_stdout().green().bold(),
                style(&r.fqcn).for_stdout().bold(),
                style(how).for_stdout().dim()
            )?;
        }
        if !self.broken.is_empty() {
            writeln!(
                f,
                "{} now missing a dependency: {}",
                style("!").for_stdout().yellow().bold(),
                self.broken.join(", ")
            )?;
        }
        Ok(())
    }
}
