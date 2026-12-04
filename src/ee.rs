//! Execution environment pipeline: `ansible-builder create`, host
//! `podman build`, ephemeral introspection, `podman push`, and catalog
//! attachment (summary annotations and/or an OCI referrer).
//!
//! With target platforms, each platform is built (`podman build
//! --platform`), introspected and pushed under `<tag>-<arch>`, and an OCI
//! image index over them is pushed under `<tag>`.
//!
//! Command construction is kept pure here so it is unit-tested without
//! Podman; [`pipeline`] runs the commands.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;

use crate::catalog::EeCatalog;
use crate::config::{self, Config, EeConfig, Registry};
use crate::oci::{Artifact, Blob};
use crate::platform::Platform;
use crate::runner::{CommandSpec, HostFacts, PODMAN};
use crate::workspace::{self, OUT_DIR};

mod index;
mod pipeline;
mod publish;
pub use index::publish_index_from_registry;
pub use pipeline::{BuiltEe, BuiltImage, build, introspect, introspect_platform};
pub use publish::{publish, short_digest};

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

    /// Tag of one platform's image: `<tag>-<suffix>`, e.g. `1.0-arm64`.
    pub fn platform_tag(&self, platform: &Platform) -> String {
        workspace::oci_tag(&format!("{}-{}", self.tag, platform.suffix()))
    }

    /// The image reference with `tag` in place of the target's tag.
    pub fn image_with_tag(&self, tag: &str) -> String {
        // The tag never contains ':', so the last ':' separates it even when
        // the registry host has a port.
        let base = self
            .image
            .rsplit_once(':')
            .map_or(self.image.as_str(), |(b, _)| b);
        format!("{base}:{tag}")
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

/// `podman build` on the host for the generated context, tagged `image`.
/// With a platform the build targets it (emulated if it is not native).
pub fn build_command(
    root: &Path,
    image: &str,
    platform: Option<&Platform>,
    annotations: &BTreeMap<String, String>,
) -> CommandSpec {
    let context = format!("{OUT_DIR}/{CONTEXT_DIR}");
    let mut spec = CommandSpec::new(PODMAN).args(["build", "--format", "oci"]);
    if let Some(p) = platform {
        spec = spec.arg("--platform").arg(p.to_string());
    }
    let mut spec = spec
        .arg("-f")
        .arg(format!("{context}/Containerfile"))
        .args(["-t", image]);
    for (k, v) in annotations {
        spec = spec.arg("--annotation").arg(format!("{k}={v}"));
        spec = spec.arg("--label").arg(format!("{k}={v}"));
    }
    spec.arg(context).cwd(root)
}

/// Ephemeral, network-less `podman run` of the introspection script. With
/// `pull` a missing image is pulled; otherwise it must exist locally.
/// With a platform, that variant of the image is run (emulated if needed).
pub fn introspect_command(
    image: &str,
    script: &Path,
    facts: HostFacts,
    pull: bool,
    platform: Option<&Platform>,
) -> CommandSpec {
    let policy = if pull {
        "--pull=missing"
    } else {
        "--pull=never"
    };
    let mut spec = CommandSpec::new(PODMAN).args(["run", "--rm", policy]);
    if let Some(p) = platform {
        spec = spec.arg("--platform").arg(p.to_string());
    }
    spec.args(["--network=none", "--entrypoint", "python3", "-v"])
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

/// Annotations on the image index: the build annotations, the platform
/// list and, if given, the catalog summary of the first platform (the
/// collection and package lists rarely differ between architectures; each
/// platform manifest carries its own summary).
pub fn index_annotations(
    ee: &EeConfig,
    target: &Target,
    base: &BTreeMap<String, String>,
    platforms: &[Platform],
    summary: Option<&EeCatalog>,
) -> BTreeMap<String, String> {
    let mut out = build_annotations(ee, target, base);
    if let Some(catalog) = summary {
        out.extend(crate::catalog::summary_annotations(
            catalog,
            &ee.annotation_prefix,
            ee.max_collections_annotation,
        ));
    }
    let list: Vec<String> = platforms.iter().map(ToString::to_string).collect();
    out.insert(
        format!("{}.platforms", ee.annotation_prefix),
        list.join(","),
    );
    out
}

/// The catalog referrer for an image index: one `catalog-<suffix>.json`
/// layer per platform, each annotated with its platform.
pub fn index_catalog_referrer(
    catalogs: &[(Platform, EeCatalog)],
    ee: &EeConfig,
    subject: oci_client::manifest::OciDescriptor,
    created: &str,
) -> Result<Artifact> {
    let mut layers = Vec::new();
    for (platform, catalog) in catalogs {
        let mut json = serde_json::to_vec_pretty(catalog)?;
        json.push(b'\n');
        layers.push(
            Blob::new(json, &ee.catalog_artifact_type).with_annotations(BTreeMap::from([
                (
                    "org.opencontainers.image.title".to_string(),
                    workspace::platform_catalog_file(&platform.suffix()),
                ),
                (
                    format!("{}.platform", ee.annotation_prefix),
                    platform.to_string(),
                ),
            ])),
        );
    }
    Ok(Artifact {
        artifact_type: Some(ee.catalog_artifact_type.clone()),
        config: Blob::empty(),
        layers,
        annotations: BTreeMap::from([(
            "org.opencontainers.image.created".to_string(),
            created.to_owned(),
        )]),
        subject: Some(subject),
    })
}

#[cfg(test)]
mod tests;
