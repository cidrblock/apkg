//! Local collection checkouts: editable (`apkg install -e DIR`) and copied
//! (`apkg install ./DIR`, [`snapshot`]).
//!
//! Editable:
//! Nothing is copied. With `-p`, `<dir>/ansible_collections/<ns>/<name>`
//! becomes a symlink to the checkout. With `--venv`, an editable wheel puts
//! one `.pth` entry on `sys.path`: the directory above the checkout's own
//! `ansible_collections/` when it already sits at
//! `.../ansible_collections/<ns>/<name>`, otherwise
//! `<venv>/apkg-editable/<ns>.<name>`, which holds a symlinked
//! `ansible_collections/<ns>/<name>` pointing at the checkout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use sha2::Digest;

use super::archive::{Archive, File, clean_path};
use super::extract::Outcome;
use super::resolve::Fetched;

/// A checkout as a resolution root.
pub fn fetched(dir: &Path, extras: &[String]) -> Result<Fetched> {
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
        mutable: true,
        extras: extras.to_vec(),
    })
}

/// A non-editable install of a checkout (`apkg install ./dir`): its files
/// are read now and installed like a released collection.
///
/// In a git work tree the files are what `git ls-files` lists, tracked
/// plus untracked-but-not-ignored, so build output, `.tox` and the like
/// stay out. Elsewhere every file is taken except `.git`, `__pycache__`,
/// `.tox`, `.venv` and `*.pyc`. Unreadable entries (links to directories,
/// tracked files deleted from disk) are listed in `skipped`.
pub fn snapshot(dir: &Path, extras: &[String]) -> Result<Fetched> {
    let mut archive = Archive::from_dir(dir)?;
    let root = archive.local.take().expect("from_dir sets local");
    let paths = match git_files(&root) {
        Some(p) => p,
        None => walk(&root)?,
    };
    let mut hash = sha2::Sha256::new();
    for rel in paths {
        let Ok(clean) = clean_path(&rel) else {
            archive.skipped.push(rel);
            continue;
        };
        let full = root.join(&clean);
        match std::fs::read(&full) {
            Ok(data) => {
                let mode = file_mode(&full);
                hash.update(clean.as_bytes());
                hash.update([0]);
                hash.update(&data);
                archive.files.insert(clean, File { data, mode });
            }
            Err(_) => archive.skipped.push(clean),
        }
    }
    let digest = format!("sha256:{}", hex::encode(hash.finalize()));
    // A checkout has galaxy.yml, not the MANIFEST.json of a built
    // collection. Write one, so the copy is recognised as an installed
    // collection (re-runs into -p, ansible-galaxy collection list).
    if !archive.files.contains_key("MANIFEST.json") {
        let manifest = serde_json::json!({
            "collection_info": &archive.info,
            "format": 1,
        });
        archive.files.insert(
            "MANIFEST.json".to_owned(),
            File {
                data: serde_json::to_vec_pretty(&manifest)?,
                mode: 0o644,
            },
        );
    }
    Ok(Fetched {
        reference: root.display().to_string(),
        digest: digest.clone(),
        layer_digest: digest,
        archive,
        mutable: true,
        extras: extras.to_vec(),
    })
}

/// `git ls-files` for `dir`, or `None` outside a git work tree.
fn git_files(dir: &Path) -> Option<Vec<String>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut files: Vec<String> = out
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    files.sort();
    files.dedup();
    Some(files)
}

const SKIP_DIRS: &[&str] = &[".git", "__pycache__", ".tox", ".venv", ".mypy_cache"];

/// Every file under `dir`, relative, minus [`SKIP_DIRS`] and `*.pyc`.
fn walk(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let here = dir.join(&rel);
        let entries =
            std::fs::read_dir(&here).with_context(|| format!("reading {}", here.display()))?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = rel.join(&name);
            if entry.path().is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                }
            } else if !name.ends_with(".pyc") {
                out.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(unix)]
fn file_mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).map_or(0o644, |m| m.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn file_mode(_path: &Path) -> u32 {
    0o644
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
