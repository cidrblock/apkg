//! The project directory, its `.apkg-out` build directory, and shared
//! settings resolved once per invocation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::Config;
use crate::runner::{CommandSpec, Toolchain};

/// Build output directory, relative to the project root.
pub const OUT_DIR: &str = ".apkg-out";
/// Catalog file name inside the build directory.
pub const CATALOG_FILE: &str = "catalog.json";

/// Everything a pipeline needs to know about where it runs.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub config: Config,
    pub toolchain: Toolchain,
}

impl Workspace {
    /// Absolute path of the build directory.
    pub fn out_dir(&self) -> PathBuf {
        self.root.join(OUT_DIR)
    }

    /// Create the build directory if needed.
    pub fn ensure_out_dir(&self) -> Result<PathBuf> {
        let dir = self.out_dir();
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(dir)
    }

    /// Remove the build directory.
    pub fn clean(&self) -> Result<()> {
        remove_dir_if_exists(&self.out_dir())
    }

    /// Run a toolchain program with `args` (paths relative to the project
    /// root, which is the working directory in both host and container mode).
    pub fn tool(&self, program: &str, args: &[&str]) -> CommandSpec {
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        self.toolchain.command(
            &self.root,
            program,
            &args,
            &crate::runner::passthrough_env(),
        )
    }

    /// Write `catalog.json` into the build directory.
    pub fn write_catalog<T: serde::Serialize>(&self, catalog: &T) -> Result<PathBuf> {
        self.write_catalog_as(CATALOG_FILE, catalog)
    }

    /// Write a catalog under `name` in the build directory.
    pub fn write_catalog_as<T: serde::Serialize>(
        &self,
        name: &str,
        catalog: &T,
    ) -> Result<PathBuf> {
        let path = self.ensure_out_dir()?.join(name);
        let mut text = serde_json::to_string_pretty(catalog)?;
        text.push('\n');
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        Ok(path)
    }

    /// Standard OCI annotations shared by every pushed manifest: creation
    /// time, Git revision when available, then `[annotations]` from
    /// `apkg.toml` (which win).
    pub fn base_annotations(&self, now: &str) -> BTreeMap<String, String> {
        base_annotations(&self.root, &self.config, now)
    }
}

/// See [`Workspace::base_annotations`]; usable without a toolchain.
pub fn base_annotations(root: &Path, config: &Config, now: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    out.insert("org.opencontainers.image.created".into(), now.to_owned());
    if let Some(rev) = git_revision(root) {
        out.insert("org.opencontainers.image.revision".into(), rev);
    }
    out.extend(config.annotations.clone());
    out
}

/// Catalog file name for one platform of a multi-platform EE build.
pub fn platform_catalog_file(suffix: &str) -> String {
    format!("catalog-{suffix}.json")
}

/// `git rev-parse HEAD` for `root`, if it is inside a Git work tree.
pub fn git_revision(root: &Path) -> Option<String> {
    let (ok, out) = CommandSpec::new("git")
        .args(["rev-parse", "HEAD"])
        .cwd(root)
        .probe()?;
    let rev = out.trim();
    (ok && rev.len() >= 40 && rev.chars().all(|c| c.is_ascii_hexdigit())).then(|| rev.to_owned())
}

/// RFC 3339 UTC timestamp, second precision.
pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn remove_dir_if_exists(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", dir.display())),
    }
}

/// Make `s` a valid OCI tag: `[A-Za-z0-9_][A-Za-z0-9._-]{0,127}`. `+`
/// (semver build metadata) becomes `_`, following Helm's convention.
pub fn oci_tag(s: &str) -> String {
    let mut tag: String = s
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '.' | '-' => c,
            _ => '_',
        })
        .take(128)
        .collect();
    if tag.starts_with(['.', '-']) {
        tag.replace_range(0..1, "_");
    }
    if tag.is_empty() {
        tag.push_str("latest");
    }
    tag
}

/// Make `s` a valid single OCI repository path component (lowercase
/// alphanumerics separated by `.`, `_`, `-`).
pub fn repo_component(s: &str) -> String {
    let lowered: String = s
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = lowered.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if trimmed.is_empty() {
        "ee".into()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert_eq!(oci_tag("1.2.3"), "1.2.3");
        assert_eq!(oci_tag("1.2.3+build.5"), "1.2.3_build.5");
        assert_eq!(oci_tag("-x"), "_x");
        assert_eq!(oci_tag(""), "latest");
        assert_eq!(oci_tag(&"a".repeat(200)).len(), 128);
    }

    #[test]
    fn repo_components() {
        assert_eq!(repo_component("My EE"), "my-ee");
        assert_eq!(repo_component("--x--"), "x");
        assert_eq!(repo_component("!!"), "ee");
        assert_eq!(repo_component("ee.minimal_2"), "ee.minimal_2");
    }

    #[test]
    fn git_revision_outside_repo_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(git_revision(dir.path()).is_none());
    }

    #[test]
    fn remove_missing_dir_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        remove_dir_if_exists(&dir.path().join("nope")).unwrap();
    }
}
