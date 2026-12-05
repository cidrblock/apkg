//! Filling an [`Inventory`] from disk.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::read::{self, CollectionMeta};
use super::{Installed, Inventory, Kind, collections_root};
use crate::install::wheel::distribution_name;
use crate::isolation::collections_in;

impl Inventory {
    pub(super) fn scan_venv(&mut self, venv: &Path) -> Result<()> {
        if !venv.join("pyvenv.cfg").is_file() {
            if !venv.exists() {
                bail!("virtualenv {} does not exist", venv.display());
            }
            bail!("{} is not a virtualenv (no pyvenv.cfg)", venv.display());
        }
        for site in crate::isolation::site_packages(venv) {
            let mut claimed = HashSet::new();
            for dist_info in read::dist_infos(&site) {
                let Some(meta) = read::read_metadata(&dist_info) else {
                    continue;
                };
                let dist = read::normalize(&meta.name);
                if dist == "ansible-core" {
                    self.ansible_core.get_or_insert(meta.version);
                    continue;
                }
                if !dist.starts_with("ansible-collection-") {
                    continue;
                }
                match self.wheel_collection(&site, &dist_info, &dist) {
                    Some(c) => {
                        claimed.insert(c.path.clone());
                        self.collections.push(c);
                    }
                    None => self.warnings.push(format!(
                        "{} {} is installed but its collection files are missing",
                        meta.name, meta.version
                    )),
                }
            }
            for found in collections_in(&site.join("ansible_collections")) {
                if !claimed.contains(&found.path) {
                    let c = self.collection(&found.fqcn, found.path, Kind::Unmanaged);
                    self.collections.push(c);
                }
            }
        }
        Ok(())
    }

    fn wheel_collection(&mut self, site: &Path, dist_info: &Path, dist: &str) -> Option<Installed> {
        let record = std::fs::read_to_string(dist_info.join("RECORD")).ok()?;
        let paths: Vec<String> = record.lines().filter_map(read::record_path).collect();
        let (kind, dir) = match paths.iter().find(|p| p.starts_with("ansible_collections/")) {
            Some(rel) => {
                let mut parts = rel.split('/').skip(1);
                let (ns, name) = (parts.next()?, parts.next()?);
                parts.next()?; // a file inside the collection, not the directory
                let dir = site.join("ansible_collections").join(ns).join(name);
                (Kind::Wheel, dir)
            }
            None => {
                let pth = paths
                    .iter()
                    .find(|p| p.ends_with(".pth") && !p.contains('/'))?;
                let text = std::fs::read_to_string(site.join(pth)).ok()?;
                let root = PathBuf::from(read::pth_entry(&text)?);
                (Kind::Editable, find_by_distribution(&root, dist)?)
            }
        };
        if !dir.is_dir() {
            return None;
        }
        let fqcn = fqcn_of(&dir)?;
        let mut c = self.collection(&fqcn, dir, kind);
        c.distribution = Some(dist.to_owned());
        c.source = read::read_source(dist_info);
        Some(c)
    }

    pub(super) fn scan_dir(&mut self, dir: &Path) -> Result<()> {
        if !dir.is_dir() {
            bail!("{} is not a directory", dir.display());
        }
        for found in collections_in(&collections_root(dir)) {
            let link =
                std::fs::symlink_metadata(&found.path).is_ok_and(|m| m.file_type().is_symlink());
            let kind = if link { Kind::Link } else { Kind::Directory };
            let c = self.collection(&found.fqcn, found.path, kind);
            self.collections.push(c);
        }
        Ok(())
    }

    fn collection(&mut self, fqcn: &str, path: PathBuf, kind: Kind) -> Installed {
        let meta = read::read_collection_meta(&path).unwrap_or_else(|e| {
            self.warnings.push(format!("{fqcn}: {e:#}"));
            CollectionMeta::default()
        });
        Installed {
            fqcn: fqcn.to_owned(),
            version: meta.version,
            kind,
            path,
            distribution: None,
            source: None,
            dependencies: meta.dependencies,
            requires_ansible: meta.requires_ansible,
        }
    }
}

/// `<ns>.<name>` from `.../<ns>/<name>`.
fn fqcn_of(dir: &Path) -> Option<String> {
    let name = dir.file_name()?.to_str()?;
    let ns = dir.parent()?.file_name()?.to_str()?;
    Some(format!("{ns}.{name}"))
}

/// The collection under `root/ansible_collections/<ns>/<name>` whose
/// distribution name is `dist`.
fn find_by_distribution(root: &Path, dist: &str) -> Option<PathBuf> {
    collections_in(&root.join("ansible_collections"))
        .into_iter()
        .find(|f| {
            f.fqcn
                .split_once('.')
                .is_some_and(|(ns, name)| distribution_name(ns, name) == dist)
        })
        .map(|f| f.path)
}
