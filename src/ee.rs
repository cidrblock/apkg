//! Execution environment pipeline: `ansible-builder create`, host
//! `podman build`, ephemeral introspection, `podman push`, and catalog
//! attachment (summary annotations and/or an OCI referrer).
//!
//! Command construction is kept pure here so it is unit-tested without
//! Podman; [`pipeline`] runs the commands.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;

use crate::catalog::EeCatalog;
use crate::config::{self, Config, EeConfig, Registry};
use crate::oci::{Artifact, Blob};
use crate::runner::{CommandSpec, HostFacts, PODMAN};
use crate::workspace::{self, OUT_DIR};

mod pipeline;
pub use pipeline::{BuiltEe, build, introspect, publish};

/// Build context directory, relative to the project root.
pub const CONTEXT_DIR: &str = "context";
/// Where the introspection script is mounted inside the EE.
pub const SCRIPT_MOUNT: &str = "/tmp/apkg-introspect.py";

/// Name, tag and references of the EE being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub tag: String,
    /// Repository path without registry host or prefix.
    pub repo: String,
    /// Full image reference used for build and push.
    pub image: String,
}

impl Target {
    /// Resolve the target. Without a registry the image is tagged under
    /// `localhost/` so it never collides with a remote name.
    pub fn resolve(
        cfg: &Config,
        root: &Path,
        registry: Option<&Registry>,
        tag: Option<&str>,
    ) -> Result<Self> {
        let raw_name = cfg.ee.name.clone().unwrap_or_else(|| {
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let name = workspace::repo_component(&raw_name);
        let tag = workspace::oci_tag(tag.or(cfg.ee.version.as_deref()).unwrap_or("latest"));
        let repo = config::expand(&cfg.registry.ee_path, &[("name", &name)])?;
        let image = match registry {
            Some(r) => r.reference(&repo, &tag),
            None => format!("localhost/{repo}:{tag}"),
        };
        Ok(Self {
            name,
            tag,
            repo,
            image,
        })
    }
}

/// `ansible-builder create` arguments (paths relative to the project root).
pub fn create_args(definition_file: &str) -> Vec<String> {
    [
        "create",
        "--file",
        definition_file,
        "--context",
        &format!("{OUT_DIR}/{CONTEXT_DIR}"),
        "--output-filename",
        "Containerfile",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// OCI annotations applied at build time from `apkg.toml` `[ee]`.
pub fn build_annotations(
    ee: &EeConfig,
    target: &Target,
    base: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = base.clone();
    let oci = |k: &str| format!("org.opencontainers.image.{k}");
    out.insert(oci("title"), target.name.clone());
    out.insert(oci("version"), target.tag.clone());
    if let Some(d) = ee.description.as_ref().filter(|d| !d.is_empty()) {
        out.insert(oci("description"), d.clone());
    }
    if !ee.maintainers.is_empty() {
        out.insert(oci("authors"), ee.maintainers.join(", "));
    }
    out
}

/// `podman build` on the host for the generated context.
pub fn build_command(
    root: &Path,
    target: &Target,
    annotations: &BTreeMap<String, String>,
) -> CommandSpec {
    let context = format!("{OUT_DIR}/{CONTEXT_DIR}");
    let mut spec = CommandSpec::new(PODMAN)
        .args(["build", "--format", "oci", "-f"])
        .arg(format!("{context}/Containerfile"))
        .args(["-t", &target.image]);
    for (k, v) in annotations {
        spec = spec.arg("--annotation").arg(format!("{k}={v}"));
        spec = spec.arg("--label").arg(format!("{k}={v}"));
    }
    spec.arg(context).cwd(root)
}

/// Ephemeral, network-less `podman run` of the introspection script. With
/// `pull` a missing image is pulled; otherwise it must exist locally.
pub fn introspect_command(image: &str, script: &Path, facts: HostFacts, pull: bool) -> CommandSpec {
    let policy = if pull {
        "--pull=missing"
    } else {
        "--pull=never"
    };
    CommandSpec::new(PODMAN)
        .args([
            "run",
            "--rm",
            policy,
            "--network=none",
            "--entrypoint",
            "python3",
            "-v",
        ])
        .arg(format!(
            "{}:{SCRIPT_MOUNT}{}",
            script.display(),
            facts.volume_suffix(true)
        ))
        .arg(image)
        .arg(SCRIPT_MOUNT)
}

/// `podman push` in OCI format so the manifest can carry annotations.
pub fn push_command(image: &str, insecure: bool) -> CommandSpec {
    let mut spec = CommandSpec::new(PODMAN).args(["push", "--format", "oci"]);
    if insecure {
        spec = spec.arg("--tls-verify=false");
    }
    spec.arg(image)
}

/// The catalog referrer artifact for an EE manifest.
pub fn catalog_referrer(
    catalog: &EeCatalog,
    ee: &EeConfig,
    subject: oci_client::manifest::OciDescriptor,
    created: &str,
) -> Result<Artifact> {
    let mut json = serde_json::to_vec_pretty(catalog)?;
    json.push(b'\n');
    let layer = Blob::new(json, &ee.catalog_artifact_type).with_annotations(BTreeMap::from([(
        "org.opencontainers.image.title".to_string(),
        workspace::CATALOG_FILE.to_string(),
    )]));
    Ok(Artifact {
        artifact_type: Some(ee.catalog_artifact_type.clone()),
        config: Blob::empty(),
        layers: vec![layer],
        annotations: BTreeMap::from([(
            "org.opencontainers.image.created".to_string(),
            created.to_owned(),
        )]),
        subject: Some(subject),
    })
}

#[cfg(test)]
mod tests;
