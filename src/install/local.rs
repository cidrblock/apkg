//! Editable installs of a local collection checkout (`apkg install -e DIR`).
//!
//! Nothing is copied. With `-p`, `<dir>/ansible_collections/<ns>/<name>`
//! becomes a symlink to the checkout. With `--venv`, an editable wheel puts
//! one `.pth` entry on `sys.path`: the directory above the checkout's own
//! `ansible_collections/` when it already sits at
//! `.../ansible_collections/<ns>/<name>`, otherwise
//! `<venv>/apkg-editable/<ns>.<name>`, which holds a symlinked
//! `ansible_collections/<ns>/<name>` pointing at the checkout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::archive::Archive;
use super::extract::Outcome;
use super::resolve::Fetched;

/// A checkout as a resolution root.
pub fn fetched(dir: &Path) -> Result<Fetched> {
    let archive = Archive::from_dir(dir)?;
    let path = archive
        .local
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Ok(Fetched {
        reference: path.clone(),
        digest: format!("local:{path}"),
        layer_digest: String::new(),
        archive,
    })
}

/// The `sys.path` entry that makes `checkout` importable as
/// `ansible_collections.<ns>.<name>`, creating the symlink tree under the
/// virtualenv when the checkout is not already laid out that way.
pub fn path_entry(checkout: &Path, namespace: &str, name: &str, venv: &Path) -> Result<PathBuf> {
    if let Some(root) = collection_root(checkout, namespace, name) {
        return Ok(root);
    }
    let venv =
        std::path::absolute(venv).with_context(|| format!("resolving {}", venv.display()))?;
    let root = venv
        .join("apkg-editable")
        .join(format!("{namespace}.{name}"));
    let link = root.join("ansible_collections").join(namespace).join(name);
    point_link(&link, checkout, true)?;
    Ok(root)
}

/// `X` when `checkout` is `X/ansible_collections/<ns>/<name>`.
pub fn collection_root(checkout: &Path, namespace: &str, name: &str) -> Option<PathBuf> {
    let mut parts = checkout.ancestors();
    let me = parts.next()?;
    let ns = parts.next()?;
    let ac = parts.next()?;
    let root = parts.next()?;
    let is = |p: &Path, want: &str| p.file_name().is_some_and(|f| f == want);
    (is(me, name) && is(ns, namespace) && is(ac, "ansible_collections")).then(|| root.to_owned())
}

/// Make `dest` (under `-p`) a symlink to `checkout`. A real directory there
/// is replaced only with `force`.
pub fn link(checkout: &Path, dest: &Path, force: bool) -> Result<Outcome> {
    point_link(dest, checkout, force)
}

fn point_link(link: &Path, target: &Path, force: bool) -> Result<Outcome> {
    let outcome = match std::fs::symlink_metadata(link) {
        Err(_) => Outcome::Installed,
        Ok(meta) if meta.file_type().is_symlink() => {
            let old = std::fs::read_link(link)?;
            if old == target {
                return Ok(Outcome::Unchanged);
            }
            std::fs::remove_file(link).with_context(|| format!("removing {}", link.display()))?;
            Outcome::Replaced(format!("link to {}", old.display()))
        }
        Ok(meta) => {
            if !force {
                bail!(
                    "{} already exists and is not a link; --force replaces it",
                    link.display()
                );
            }
            if meta.is_dir() {
                std::fs::remove_dir_all(link)
            } else {
                std::fs::remove_file(link)
            }
            .with_context(|| format!("removing {}", link.display()))?;
            Outcome::Replaced("existing copy".into())
        }
    };
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    symlink(target, link)?;
    Ok(outcome)
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("linking {} to {}", link.display(), target.display()))
}

#[cfg(not(unix))]
fn symlink(_target: &Path, link: &Path) -> Result<()> {
    bail!(
        "editable installs need symlinks, which apkg supports on Linux and macOS only ({})",
        link.display()
    )
}
