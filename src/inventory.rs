//! What is installed in a virtualenv or a collections directory: the data
//! behind `apkg list`, `tree`, `check` and `uninstall`.
//!
//! A virtualenv is read from disk, without running Python:
//!
//! * **Collection wheels** (`ansible_collection_<ns>_<name>-*.dist-info`):
//!   the collection is the directory the wheel's `RECORD` lists under
//!   `ansible_collections/`.
//! * **Editable wheels** hold one `.pth` file instead; the collection is
//!   found under the directory that line names.
//! * **Unmanaged** collections sit in `site-packages/ansible_collections`
//!   with no distribution (put there by `ansible-galaxy`, e.g. by ade).
//!
//! A `-p` directory holds collection directories, or symlinks to
//! checkouts (`apkg install -e DIR -p ...`).
//!
//! Versions and dependencies come from each collection's `MANIFEST.json`
//! (else `galaxy.yml`), `requires_ansible` from `meta/runtime.yml`.

pub mod pep440;
mod read;
mod scan;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

/// Where to look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Venv(PathBuf),
    /// A collections directory: the one holding `ansible_collections/`, or
    /// that `ansible_collections/` directory itself.
    CollectionsPath(PathBuf),
}

impl Location {
    pub fn path(&self) -> &Path {
        match self {
            Self::Venv(p) | Self::CollectionsPath(p) => p,
        }
    }

    /// The same location as an isolation destination.
    pub fn dest(&self) -> crate::isolation::Dest<'_> {
        match self {
            Self::Venv(p) => crate::isolation::Dest::Venv(p),
            Self::CollectionsPath(p) => crate::isolation::Dest::CollectionsPath(p),
        }
    }
}

/// How a collection got where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A collection wheel.
    Wheel,
    /// An editable wheel (a `.pth` pointing at a checkout).
    Editable,
    /// In `site-packages/ansible_collections` with no distribution.
    Unmanaged,
    /// A directory under `-p`.
    Directory,
    /// A symlink under `-p` (an editable checkout).
    Link,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wheel => "wheel",
            Self::Editable => "editable",
            Self::Unmanaged => "unmanaged",
            Self::Directory => "directory",
            Self::Link => "link",
        }
    }
}

/// One installed collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub fqcn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub kind: Kind,
    /// The collection directory (for an editable wheel, in the checkout).
    pub path: PathBuf,
    /// The Python distribution, for wheels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distribution: Option<String>,
    /// Where apkg got it (`apkg.json` in the wheel).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Collection dependencies: FQCN → version range.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_ansible: Option<String>,
}

/// Everything installed in one location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub location: Location,
    /// Sorted by FQCN.
    pub collections: Vec<Installed>,
    /// The ansible-core version in a virtualenv.
    pub ansible_core: Option<String>,
    /// Problems found while reading.
    pub warnings: Vec<String>,
}

impl Inventory {
    pub fn scan(location: Location) -> Result<Self> {
        let mut inv = Self {
            location: location.clone(),
            collections: Vec::new(),
            ansible_core: None,
            warnings: Vec::new(),
        };
        match &location {
            Location::Venv(venv) => inv.scan_venv(venv)?,
            Location::CollectionsPath(dir) => inv.scan_dir(dir)?,
        }
        inv.collections.sort_by(|a, b| a.fqcn.cmp(&b.fqcn));
        Ok(inv)
    }

    pub fn get(&self, fqcn: &str) -> Option<&Installed> {
        self.collections.iter().find(|c| c.fqcn == fqcn)
    }

    /// Installed collections that depend on `fqcn`.
    pub fn dependents(&self, fqcn: &str) -> Vec<&Installed> {
        self.collections
            .iter()
            .filter(|c| c.fqcn != fqcn && c.dependencies.contains_key(fqcn))
            .collect()
    }

    /// `fqcn → version` of everything with a known version.
    pub fn versions(&self) -> HashMap<String, String> {
        self.collections
            .iter()
            .filter_map(|c| Some((c.fqcn.clone(), c.version.clone()?)))
            .collect()
    }
}

/// `dir/ansible_collections`, or `dir` when it already is one.
pub fn collections_root(dir: &Path) -> PathBuf {
    if dir.file_name().is_some_and(|f| f == "ansible_collections") {
        dir.to_path_buf()
    } else {
        dir.join("ansible_collections")
    }
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod pep440_tests;
#[cfg(test)]
mod tests;
