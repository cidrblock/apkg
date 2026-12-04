//! A collection `.tar.gz` read fully into memory, with every path checked
//! so nothing can escape the collection directory on extraction.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::collection::CollectionInfo;

/// One regular file in the collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub data: Vec<u8>,
    /// Unix permission bits from the tar header (0o644, 0o755, ...).
    pub mode: u32,
}

/// The files of a collection, keyed by relative path (`plugins/x.py`).
///
/// Symlinks that point at a file inside the archive are stored as copies
/// of their target: wheels cannot hold symlinks, and a copy behaves the
/// same for Ansible. Symlinks that point outside the archive or at a
/// directory are dropped and listed in `skipped`.
///
/// For a local checkout (`apkg install -e`), `files` is empty and `local`
/// is the directory: metadata is read from disk on demand and the files
/// themselves stay where they are.
#[derive(Debug, Clone)]
pub struct Archive {
    pub files: BTreeMap<String, File>,
    pub info: CollectionInfo,
    pub skipped: Vec<String>,
    pub local: Option<PathBuf>,
}

impl Archive {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut links: Vec<(String, String)> = Vec::new();
        let mut skipped = Vec::new();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        for entry in tar.entries().context("not a gzip tar archive")? {
            let mut entry = entry.context("corrupt tar entry")?;
            let raw = entry.path()?.to_string_lossy().into_owned();
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            let path = clean_path(&raw)?;
            if kind.is_file() {
                let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
                let mut data = Vec::with_capacity(entry.size() as usize);
                entry.read_to_end(&mut data)?;
                files.insert(path, File { data, mode });
            } else if kind.is_symlink() || kind.is_hard_link() {
                let target = entry
                    .link_name()?
                    .map(|t| t.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // Hard link targets are archive-relative; symlinks are
                // relative to the link's directory.
                let resolved = if kind.is_hard_link() {
                    clean_path(&target).ok()
                } else {
                    resolve_link(&path, &target)
                };
                match resolved {
                    Some(t) => links.push((path, t)),
                    None => skipped.push(path),
                }
            } else {
                skipped.push(path);
            }
        }
        for (path, target) in links {
            match files.get(&target).cloned() {
                Some(f) => {
                    files.insert(path, f);
                }
                None => skipped.push(path),
            }
        }
        let manifest = files
            .get("MANIFEST.json")
            .context("archive has no MANIFEST.json at its root")?;
        let info = serde_json::from_slice::<serde_json::Value>(&manifest.data)
            .ok()
            .and_then(|v| serde_json::from_value(v.get("collection_info")?.clone()).ok())
            .context("MANIFEST.json has no valid collection_info")?;
        Ok(Self {
            files,
            info,
            skipped,
            local: None,
        })
    }

    /// A local collection checkout: `galaxy.yml` gives the metadata.
    pub fn from_dir(dir: &std::path::Path) -> Result<Self> {
        let dir = dir
            .canonicalize()
            .with_context(|| format!("{} not found", dir.display()))?;
        let galaxy = dir.join("galaxy.yml");
        let text = std::fs::read_to_string(&galaxy)
            .with_context(|| format!("{} has no galaxy.yml", dir.display()))?;
        let info: CollectionInfo =
            yaml_serde::from_str(&text).with_context(|| format!("parsing {}", galaxy.display()))?;
        if info.namespace.is_empty() || info.name.is_empty() || info.version.is_empty() {
            bail!(
                "{}: namespace, name and version are required",
                galaxy.display()
            );
        }
        Ok(Self {
            files: BTreeMap::new(),
            info,
            skipped: Vec::new(),
            local: Some(dir),
        })
    }

    /// File contents as UTF-8 text, if present.
    pub fn text(&self, path: &str) -> Option<String> {
        if let Some(dir) = &self.local {
            let bytes = std::fs::read(dir.join(clean_path(path).ok()?)).ok()?;
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        self.files
            .get(path)
            .map(|f| String::from_utf8_lossy(&f.data).into_owned())
    }

    /// Whether the collection has a file at `path` (already cleaned).
    pub fn has(&self, path: &str) -> bool {
        match &self.local {
            Some(dir) => dir.join(path).is_file(),
            None => self.files.contains_key(path),
        }
    }

    /// `namespace.name`.
    pub fn fqcn(&self) -> String {
        format!("{}.{}", self.info.namespace, self.info.name)
    }
}

/// Normalize an archive path and reject anything that could escape the
/// destination: absolute paths, `..`, and empty names.
pub fn clean_path(raw: &str) -> Result<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => bail!("archive path '{raw}' leaves the collection directory"),
            p => parts.push(p),
        }
    }
    if raw.starts_with('/') {
        bail!("archive path '{raw}' is absolute");
    }
    if parts.is_empty() {
        bail!("empty archive path");
    }
    Ok(parts.join("/"))
}

/// Resolve `target` relative to the directory of `link` (a symlink, or a
/// file that names another); `None` if it is absolute or climbs out of the
/// archive.
pub fn resolve_link(link: &str, target: &str) -> Option<String> {
    if target.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}
