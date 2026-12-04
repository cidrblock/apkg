//! Project detection (EE vs. collection) and metadata parsing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

pub const EE_FILES: &[&str] = &["execution-environment.yml", "execution-environment.yaml"];
pub const GALAXY_FILES: &[&str] = &["galaxy.yml", "galaxy.yaml"];

/// What a project directory builds.
// One value per invocation, so the size difference is irrelevant.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Project {
    Ee(EeProject),
    Collection(CollectionProject),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EeProject {
    pub root: PathBuf,
    /// Definition file name relative to `root`.
    pub file: String,
    pub definition: EeDefinition,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionProject {
    pub root: PathBuf,
    pub file: String,
    pub galaxy: GalaxyMeta,
}

/// The subset of `execution-environment.yml` that `apkg` reads. Everything
/// else is passed through untouched to `ansible-builder`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct EeDefinition {
    pub version: u32,
    #[serde(default)]
    pub images: Option<EeImages>,
    /// Version 1/2 base image key.
    #[serde(default)]
    pub build_arg_defaults: Option<BTreeMap<String, yaml_serde::Value>>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct EeImages {
    pub base_image: Option<EeImage>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct EeImage {
    pub name: String,
}

impl EeDefinition {
    /// Base image reference, if declared.
    pub fn base_image(&self) -> Option<String> {
        if let Some(name) = self
            .images
            .as_ref()
            .and_then(|i| i.base_image.as_ref())
            .map(|b| b.name.clone())
        {
            return Some(name);
        }
        self.build_arg_defaults
            .as_ref()
            .and_then(|m| m.get("EE_BASE_IMAGE"))
            .and_then(|v| v.as_str().map(str::to_owned))
    }
}

/// `galaxy.yml` metadata used for annotations and OCI paths.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct GalaxyMeta {
    pub namespace: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub license: Vec<String>,
    #[serde(default)]
    pub license_file: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub documentation: Option<String>,
}

impl GalaxyMeta {
    /// Name of the tarball `ansible-galaxy collection build` produces.
    pub fn tarball_name(&self) -> String {
        format!("{}-{}-{}.tar.gz", self.namespace, self.name, self.version)
    }

    fn validate(&self) -> Result<()> {
        let ident = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && !s.starts_with(|c: char| c.is_ascii_digit() || c == '_')
        };
        if !ident(&self.namespace) {
            bail!("galaxy.yml: invalid namespace '{}'", self.namespace);
        }
        if !ident(&self.name) {
            bail!("galaxy.yml: invalid name '{}'", self.name);
        }
        if self.version.trim().is_empty() {
            bail!("galaxy.yml: version is empty");
        }
        Ok(())
    }
}

fn find(root: &Path, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find(|n| root.join(n).is_file())
        .map(|n| (*n).to_owned())
}

/// Detect and parse the project at `root`.
pub fn detect(root: &Path) -> Result<Project> {
    let ee = find(root, EE_FILES);
    let galaxy = find(root, GALAXY_FILES);
    match (ee, galaxy) {
        (Some(_), Some(_)) => bail!(
            "{} contains both an execution-environment.yml and a galaxy.yml; \
             point --path at one of them",
            root.display()
        ),
        (Some(file), None) => {
            let text = read(root, &file)?;
            let definition = parse_ee(&text).with_context(|| format!("parsing {file}"))?;
            Ok(Project::Ee(EeProject {
                root: root.to_owned(),
                file,
                definition,
            }))
        }
        (None, Some(file)) => {
            let text = read(root, &file)?;
            let galaxy = parse_galaxy(&text).with_context(|| format!("parsing {file}"))?;
            Ok(Project::Collection(CollectionProject {
                root: root.to_owned(),
                file,
                galaxy,
            }))
        }
        (None, None) => bail!(
            "no execution-environment.yml or galaxy.yml found in {}",
            root.display()
        ),
    }
}

fn read(root: &Path, file: &str) -> Result<String> {
    let path = root.join(file);
    std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
}

/// Parse and validate an EE definition.
pub fn parse_ee(text: &str) -> Result<EeDefinition> {
    let def: EeDefinition = yaml_serde::from_str(text)?;
    match def.version {
        1..=3 => {}
        v => bail!("unsupported execution-environment.yml version {v} (expected 1, 2 or 3)"),
    }
    if def.version == 3 && def.base_image().is_none() {
        bail!("execution-environment.yml version 3 requires images.base_image.name");
    }
    Ok(def)
}

/// Parse and validate `galaxy.yml`.
pub fn parse_galaxy(text: &str) -> Result<GalaxyMeta> {
    let meta: GalaxyMeta = yaml_serde::from_str(text)?;
    meta.validate()?;
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EE_V3: &str = "version: 3\nimages:\n  base_image:\n    name: quay.io/fedora/fedora:41\ndependencies:\n  galaxy:\n    collections:\n      - amazon.aws\n";
    const GALAXY: &str = "namespace: acme\nname: net\nversion: 1.2.3\nreadme: README.md\nauthors: [Jane <j@x.io>]\nlicense: [MIT]\ntags: [networking]\ndependencies:\n  ansible.utils: '>=2.0.0'\n";

    #[test]
    fn parses_ee_v3() {
        let d = parse_ee(EE_V3).unwrap();
        assert_eq!(d.base_image().as_deref(), Some("quay.io/fedora/fedora:41"));
    }

    #[test]
    fn parses_ee_v1_base_image() {
        let d =
            parse_ee("version: 1\nbuild_arg_defaults:\n  EE_BASE_IMAGE: quay.io/x/y:1\n").unwrap();
        assert_eq!(d.base_image().as_deref(), Some("quay.io/x/y:1"));
    }

    #[test]
    fn rejects_bad_ee() {
        assert!(parse_ee("version: 9\n").is_err());
        assert!(parse_ee("version: 3\n").is_err());
        assert!(parse_ee("- not a map").is_err());
    }

    #[test]
    fn parses_galaxy() {
        let g = parse_galaxy(GALAXY).unwrap();
        assert_eq!(g.tarball_name(), "acme-net-1.2.3.tar.gz");
        assert_eq!(g.dependencies["ansible.utils"], ">=2.0.0");
        assert_eq!(g.license, vec!["MIT"]);
    }

    #[test]
    fn rejects_bad_galaxy() {
        assert!(parse_galaxy("namespace: Acme\nname: net\nversion: 1.0.0\n").is_err());
        assert!(parse_galaxy("namespace: acme\nname: net\nversion: ''\n").is_err());
        assert!(parse_galaxy("namespace: acme\nname: net\n").is_err());
    }

    #[test]
    fn detects_projects() {
        let dir = tempfile::tempdir().unwrap();
        assert!(detect(dir.path()).is_err());

        std::fs::write(dir.path().join("galaxy.yml"), GALAXY).unwrap();
        assert!(matches!(
            detect(dir.path()).unwrap(),
            Project::Collection(_)
        ));

        std::fs::write(dir.path().join("execution-environment.yml"), EE_V3).unwrap();
        let err = detect(dir.path()).unwrap_err().to_string();
        assert!(err.contains("both"), "{err}");

        std::fs::remove_file(dir.path().join("galaxy.yml")).unwrap();
        match detect(dir.path()).unwrap() {
            Project::Ee(p) => assert_eq!(p.file, "execution-environment.yml"),
            other => panic!("unexpected {other:?}"),
        }
    }
}
