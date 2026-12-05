//! `--isolation cfg`: set `collections_path` in `./ansible.cfg`.
//!
//! `collections_path = .` resolves to the directory holding `ansible.cfg`,
//! which has no `ansible_collections` of its own, so ansible-core searches
//! nothing before `sys.path` and uses exactly the venv's collections. With
//! `-p DIR` the value is `DIR` instead.
//!
//! Unlike ade, apkg never edits `~/.ansible.cfg` (that would change every
//! workspace). When no `./ansible.cfg` exists but another config file is in
//! effect, the new `./ansible.cfg` starts as a copy of it: ansible-core
//! reads only one config file, and Galaxy servers or other settings there
//! must keep working in this directory.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use super::edit::set_collections_path;
use super::{Dest, ENV_PATH, ENV_PATHS, SearchPath, normalize, resolve_entry, unquote};
use crate::galaxy::ansible_cfg::Inputs;
use crate::galaxy::ini::Ini;

/// What `--isolation cfg` did to `./ansible.cfg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CfgAction {
    pub path: PathBuf,
    /// The `collections_path` value.
    pub value: String,
    pub action: Action,
    /// Copied from this file when `./ansible.cfg` was created.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copied_from: Option<PathBuf>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Unchanged,
    Updated,
    Created,
}

impl fmt::Display for CfgAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        let set = format!("collections_path = {}", self.value);
        let would = if self.dry_run { "would " } else { "" };
        match (self.action, &self.copied_from) {
            (Action::Unchanged, _) => write!(
                f,
                "{path} already has {set}: ansible-core uses only this workspace's collections"
            ),
            (Action::Updated, _) => {
                write!(f, "{would}set {set} in {path} to isolate this workspace")
            }
            (Action::Created, Some(from)) => write!(
                f,
                "{would}create {path} with {set} to isolate this workspace, starting from a copy \
                 of {} (ansible-core reads only one config file)",
                from.display()
            ),
            (Action::Created, None) => {
                write!(
                    f,
                    "{would}create {path} with {set} to isolate this workspace"
                )
            }
        }
    }
}

pub(super) fn apply(
    inputs: &Inputs,
    cwd: &Path,
    dest: Dest<'_>,
    dry_run: bool,
) -> Result<CfgAction> {
    for var in [ENV_PATH, ENV_PATHS] {
        if inputs.env.get(var).is_some_and(|v| !v.trim().is_empty()) {
            bail!(
                "--isolation cfg: ${var} is set and overrides ansible.cfg; unset it, or use \
                 --isolation warn"
            );
        }
    }
    let target = cwd.join("ansible.cfg");
    if let Some(p) = inputs.env.get("ANSIBLE_CONFIG").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        let p = if p.is_dir() { p.join("ansible.cfg") } else { p };
        if normalize(&cwd.join(&p)) != normalize(&target) {
            bail!(
                "--isolation cfg: $ANSIBLE_CONFIG points at {}, so ansible-core would not read \
                 ./ansible.cfg; unset it, or use --isolation warn",
                p.display()
            );
        }
    }
    world_writable_check(cwd)?;
    if matches!(dest, Dest::Venv(_)) && !SearchPath::resolve(inputs, cwd).scan_sys_path {
        bail!(
            "--isolation cfg: collections_scan_sys_path is off, so ansible-core never looks in \
             a virtualenv; turn it back on first"
        );
    }
    let value = cfg_value(cwd, dest);
    let mut action = CfgAction {
        path: target.clone(),
        value: value.clone(),
        action: Action::Created,
        copied_from: None,
        dry_run,
    };
    let home = inputs.home.as_deref();
    let text = if target.is_file() {
        let text = std::fs::read_to_string(&target)
            .with_context(|| format!("reading {}", target.display()))?;
        let current = Ini::parse(&text)
            .with_context(|| format!("parsing {}", target.display()))?
            .get("defaults", "collections_path")
            .map(|v| unquote(v.trim()).to_owned());
        if current.is_some_and(|c| resolve_entry(&c, cwd, home) == resolve_entry(&value, cwd, home))
        {
            action.action = Action::Unchanged;
            action.dry_run = false;
            return Ok(action);
        }
        action.action = Action::Updated;
        text
    } else if let Some((from, _)) = &inputs.config {
        action.copied_from = Some(from.clone());
        std::fs::read_to_string(from).with_context(|| format!("reading {}", from.display()))?
    } else {
        String::new()
    };
    if !dry_run {
        std::fs::write(&target, set_collections_path(&text, &value))
            .with_context(|| format!("writing {}", target.display()))?;
    }
    Ok(action)
}

/// `.` for a venv; the `-p` directory, relative when it is inside `cwd`.
fn cfg_value(cwd: &Path, dest: Dest<'_>) -> String {
    match dest {
        Dest::Venv(_) => ".".to_owned(),
        Dest::CollectionsPath(p) => {
            let abs = normalize(&cwd.join(p));
            match abs.strip_prefix(normalize(cwd)) {
                Ok(rel) if rel.as_os_str().is_empty() => ".".to_owned(),
                Ok(rel) => rel.display().to_string(),
                Err(_) => abs.display().to_string(),
            }
        }
    }
}

/// ansible-core ignores `./ansible.cfg` in a world-writable directory.
#[cfg(unix)]
fn world_writable_check(cwd: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(cwd)
        .with_context(|| format!("reading {}", cwd.display()))?
        .permissions()
        .mode();
    if mode & 0o002 != 0 {
        bail!(
            "--isolation cfg: {} is world-writable, and ansible-core ignores an ansible.cfg there",
            cwd.display()
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn world_writable_check(_: &Path) -> Result<()> {
    Ok(())
}
