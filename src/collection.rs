//! Standalone collection pipeline: `ansible-galaxy collection build`, tarball
//! inspection, and native OCI artifact push.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::CollectionConfig;
use crate::oci::{Artifact, Blob};
use crate::workspace;

mod pipeline;
mod stage;
pub use pipeline::{GalaxyTarget, build, publish, publish_galaxy, repository};
pub use stage::stage;

/// `collection_info` from a built tarball's `MANIFEST.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct CollectionInfo {
    pub namespace: String,
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub readme: Option<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
    pub license: Vec<String>,
    pub license_file: Option<String>,
    pub dependencies: BTreeMap<String, String>,
    pub repository: Option<String>,
    pub documentation: Option<String>,
    pub homepage: Option<String>,
    pub issues: Option<String>,
}

#[derive(Deserialize)]
struct ManifestJson {
    collection_info: CollectionInfo,
}

/// What apkg needs from a collection tarball.
#[derive(Debug, Clone)]
pub struct Tarball {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub manifest_json: Vec<u8>,
    pub info: CollectionInfo,
    pub readme: Option<Vec<u8>>,
    pub file_count: usize,
}

/// `catalog.json` for a collection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CollectionCatalog {
    pub schema_version: String,
    pub kind: String,
    pub collected_at: String,
    pub collection: CollectionInfo,
    pub file_count: usize,
    pub sha256: String,
}

impl Tarball {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(path, bytes)
    }

    /// Parse tarball bytes, extracting `MANIFEST.json` and the README.
    pub fn from_bytes(path: &Path, bytes: Vec<u8>) -> Result<Self> {
        let mut wanted: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut file_count = 0;
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
        for entry in archive.entries().context("not a gzip tar archive")? {
            let mut entry = entry.context("corrupt tar entry")?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            file_count += 1;
            let name = entry
                .path()?
                .to_string_lossy()
                .trim_start_matches("./")
                .to_owned();
            if !name.contains('/')
                && (name == "MANIFEST.json" || name.to_lowercase().starts_with("readme"))
            {
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf)?;
                wanted.insert(name, buf);
            }
        }
        let manifest_json = wanted
            .remove("MANIFEST.json")
            .with_context(|| format!("{} has no MANIFEST.json", path.display()))?;
        let info = serde_json::from_slice::<ManifestJson>(&manifest_json)
            .context("MANIFEST.json has no valid collection_info")?
            .collection_info;
        let readme = wanted.remove(info.readme.as_deref().unwrap_or("README.md"));
        Ok(Self {
            path: path.to_owned(),
            bytes,
            manifest_json,
            info,
            readme,
            file_count,
        })
    }

    pub fn catalog(&self, now: &str) -> CollectionCatalog {
        CollectionCatalog {
            schema_version: "1.0".into(),
            kind: "collection".into(),
            collected_at: now.to_owned(),
            collection: self.info.clone(),
            file_count: self.file_count,
            sha256: crate::oci::sha256_digest(&self.bytes),
        }
    }

    /// OCI tag for this collection's version.
    pub fn tag(&self) -> String {
        workspace::oci_tag(&self.info.version)
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                format!(
                    "{}-{}-{}.tar.gz",
                    self.info.namespace, self.info.name, self.info.version
                )
            })
    }
}

/// OCI and portal annotations for a collection manifest.
pub fn annotations(info: &CollectionInfo, cfg: &CollectionConfig) -> BTreeMap<String, String> {
    let oci = |k: &str| format!("org.opencontainers.image.{k}");
    let portal = |k: &str| format!("{}.{k}", cfg.annotation_prefix);
    let deps = (!info.dependencies.is_empty())
        .then(|| serde_json::to_string(&info.dependencies).unwrap_or_default());
    [
        (
            oci("title"),
            Some(format!("{}.{}", info.namespace, info.name)),
        ),
        (oci("version"), Some(info.version.clone())),
        (oci("description"), info.description.clone()),
        (oci("authors"), Some(info.authors.join(", "))),
        (oci("licenses"), Some(info.license.join(" OR "))),
        (oci("url"), info.homepage.clone()),
        (oci("source"), info.repository.clone()),
        (oci("documentation"), info.documentation.clone()),
        (portal("namespace"), Some(info.namespace.clone())),
        (portal("name"), Some(info.name.clone())),
        (portal("tags"), Some(info.tags.join(","))),
        (portal("dependencies"), deps),
        (portal("issues"), info.issues.clone()),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.filter(|v| !v.is_empty()).map(|v| (k, v)))
    .collect()
}

fn title(name: String) -> BTreeMap<String, String> {
    BTreeMap::from([("org.opencontainers.image.title".to_string(), name)])
}

/// The OCI artifact for a collection tarball. `extra` annotations are
/// applied first so collection metadata always wins.
pub fn artifact(t: &Tarball, cfg: &CollectionConfig, extra: &BTreeMap<String, String>) -> Artifact {
    let mut layers = vec![
        Blob::new(t.bytes.clone(), &cfg.layer_media_type).with_annotations(title(t.file_name())),
    ];
    if let (true, Some(readme)) = (cfg.include_readme, &t.readme) {
        let name = t.info.readme.clone().unwrap_or_else(|| "README.md".into());
        layers
            .push(Blob::new(readme.clone(), &cfg.readme_media_type).with_annotations(title(name)));
    }
    let mut all = extra.clone();
    all.extend(annotations(&t.info, cfg));
    Artifact {
        artifact_type: Some(cfg.artifact_type.clone()),
        config: Blob::new(t.manifest_json.clone(), &cfg.config_media_type),
        layers,
        annotations: all,
        subject: None,
    }
}

#[cfg(test)]
mod tests;
