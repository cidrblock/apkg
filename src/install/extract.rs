//! Content-only install: unpack a collection into
//! `<dir>/ansible_collections/<namespace>/<name>/`, the layout
//! `ansible-galaxy collection install -p <dir>` produces.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::archive::Archive;

/// What happened to the destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    /// Replaced a different version (the old version).
    Replaced(String),
    /// The same version was already there; nothing written.
    Unchanged,
}

/// Destination directory for a collection under `collections_path`.
pub fn destination(collections_path: &Path, namespace: &str, name: &str) -> PathBuf {
    collections_path
        .join("ansible_collections")
        .join(namespace)
        .join(name)
}

/// Version recorded in an installed collection's `MANIFEST.json`.
pub fn installed_version(dest: &Path) -> Option<String> {
    let text = std::fs::read(dest.join("MANIFEST.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&text).ok()?;
    Some(
        v.get("collection_info")?
            .get("version")?
            .as_str()?
            .to_owned(),
    )
}

/// Unpack `archive` to `dest`. An existing install of the same version is
/// left alone unless `force`. The new tree is written next to `dest` and
/// swapped in, so a failure never leaves a half-written collection.
pub fn install(archive: &Archive, dest: &Path, force: bool) -> Result<Outcome> {
    let previous = installed_version(dest);
    if !force && previous.as_deref() == Some(archive.info.version.as_str()) {
        return Ok(Outcome::Unchanged);
    }
    if previous.is_none() && dest.exists() && !force {
        bail!(
            "{} exists but is not an installed collection (no MANIFEST.json); \
             it may be a source checkout. Remove it or pass --force",
            dest.display()
        );
    }
    let parent = dest.parent().context("destination has no parent")?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let staging = tempfile::Builder::new()
        .prefix(".apkg-")
        .tempdir_in(parent)
        .with_context(|| format!("creating a staging directory in {}", parent.display()))?;
    for (path, file) in &archive.files {
        let target = staging.path().join(path);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&target, &file.data)
            .with_context(|| format!("writing {}", target.display()))?;
        set_mode(&target, file.mode)?;
    }
    let staged = staging.keep();
    if dest.exists() {
        std::fs::remove_dir_all(dest).with_context(|| format!("removing {}", dest.display()))?;
    }
    std::fs::rename(&staged, dest).with_context(|| format!("moving into {}", dest.display()))?;
    Ok(match previous {
        Some(v) => Outcome::Replaced(v),
        None => Outcome::Installed,
    })
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Keep the owner able to read and write whatever the archive says.
    let mode = (mode & 0o777) | 0o600;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}
