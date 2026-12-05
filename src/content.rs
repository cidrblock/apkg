//! Content types: the one place that lists what apkg can package.
//!
//! Every content type (execution environment, collection, and future ones
//! such as AI skills, AI plugins or automation flows) is one
//! [`ContentType`] descriptor plus one implementation of [`Content`].
//! Detection, `apkg.toml` `[project] type`, flag checks and the `build` /
//! `publish` commands all go through this table, so adding a type means
//! adding a module under `content/` and an entry in [`TYPES`]; the command
//! line and dispatch code do not change. See `docs/.../design/content-types.md`.

use std::path::Path;

use anyhow::{Result, bail};

use crate::config::Registry;
use crate::detect::Project;
use crate::platform::Platform;
use crate::report::Report;
use crate::workspace::Workspace;

mod collection;
mod ee;

pub use collection::COLLECTION;
pub use ee::EE;

/// Static description of one content type.
#[derive(Debug)]
pub struct ContentType {
    /// Identifier used in `apkg.toml` (`[project] type`) and `--json`
    /// reports.
    pub id: &'static str,
    /// Plural, for messages ("execution environments").
    pub plural: &'static str,
    /// Short plural, for messages ("EEs").
    pub short_plural: &'static str,
    /// Manifest files that mark a project of this type, in priority order.
    pub manifests: &'static [&'static str],
    /// External tool the toolchain must provide to build this type.
    pub tool: &'static str,
    /// Whether `--platform` / `[ee] platforms` apply.
    pub multi_platform: bool,
    /// Whether it can be published to a Galaxy server (`--server`).
    pub galaxy: bool,
    /// Parse the manifest `file` in `root` into a project.
    pub parse: fn(root: &Path, file: String) -> Result<Project>,
}

/// Every content type apkg knows, in detection order.
pub static TYPES: &[&ContentType] = &[&EE, &COLLECTION];

/// Look a type up by its `apkg.toml` id.
pub fn by_id(id: &str) -> Result<&'static ContentType> {
    TYPES.iter().copied().find(|t| t.id == id).ok_or_else(|| {
        let known: Vec<_> = TYPES.iter().map(|t| t.id).collect();
        anyhow::anyhow!(
            "unknown content type '{id}' in apkg.toml [project] type; expected one of: {}",
            known.join(", ")
        )
    })
}

/// Inputs to `apkg build`, already resolved from flags and config.
#[derive(Debug, Default)]
pub struct BuildOptions {
    pub registry: Option<Registry>,
    pub tag: Option<String>,
    pub platforms: Vec<Platform>,
    pub introspect: bool,
    pub keep_build_dir: bool,
}

/// Inputs to `apkg publish`. The registry is resolved lazily because some
/// targets (a Galaxy server alone) need none.
pub struct PublishOptions<'a> {
    pub registry: &'a dyn Fn() -> Result<Registry>,
    /// `--registry` was given explicitly.
    pub registry_flag: bool,
    /// `--server`: an `ansible.cfg` Galaxy server name or URL.
    pub server: Option<String>,
    pub wait: bool,
    pub import_timeout: std::time::Duration,
    pub tag: Option<String>,
    pub platforms: Vec<Platform>,
    pub introspect: bool,
    pub keep_build_dir: bool,
    pub dry_run: bool,
    pub index: bool,
    pub rt: &'a tokio::runtime::Runtime,
}

/// What every content type implements.
pub trait Content {
    fn content_type(&self) -> &'static ContentType;
    /// Build locally; the report names what was produced.
    fn build(&self, ws: &Workspace, opts: &BuildOptions) -> Result<Report>;
    /// Build and publish to the requested targets.
    fn publish(&self, ws: &Workspace, opts: &PublishOptions<'_>) -> Result<Report>;
}

impl Project {
    /// The project as its content type's implementation.
    pub fn content(&self) -> &dyn Content {
        match self {
            Project::Ee(p) => p,
            Project::Collection(p) => p,
        }
    }
}

/// Reject flags the type does not support, with messages naming the types
/// that do.
pub fn check_flags(t: &ContentType, platforms: bool, server: bool) -> Result<()> {
    let names = |pred: fn(&ContentType) -> bool| {
        TYPES
            .iter()
            .filter(|t| pred(t))
            .map(|t| t.plural)
            .collect::<Vec<_>>()
            .join(" and ")
    };
    if platforms && !t.multi_platform {
        bail!("--platform applies only to {}", names(|t| t.multi_platform));
    }
    if server && !t.galaxy {
        bail!(
            "--server publishes {}; {} go to a registry",
            names(|t| t.galaxy),
            t.short_plural
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_manifests_are_unique() {
        let mut ids: Vec<_> = TYPES.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TYPES.len());
        let mut files: Vec<_> = TYPES.iter().flat_map(|t| t.manifests.iter()).collect();
        let n = files.len();
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), n);
    }

    #[test]
    fn looks_up_by_id() {
        assert_eq!(by_id("ee").unwrap().id, "ee");
        assert_eq!(by_id("collection").unwrap().tool, "ansible-galaxy");
        let err = by_id("skill").unwrap_err().to_string();
        assert!(err.contains("ee, collection"), "{err}");
    }

    #[test]
    fn flag_messages_unchanged() {
        let err = check_flags(&COLLECTION, true, false)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "--platform applies only to execution environments");
        let err = check_flags(&EE, false, true).unwrap_err().to_string();
        assert_eq!(err, "--server publishes collections; EEs go to a registry");
        check_flags(&EE, true, false).unwrap();
        check_flags(&COLLECTION, false, true).unwrap();
    }
}
