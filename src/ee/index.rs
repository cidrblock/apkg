//! `apkg index`: join platform images already published under
//! `<tag>-<arch>` into one image index under `<tag>`.
//!
//! This is the native-runner CI path: each runner runs
//! `apkg publish --platform <its arch> --no-index`, then one job runs
//! `apkg index`. Emulated builds of Python wheels are slow; native runners
//! avoid emulation entirely.

use std::path::Path;

use anyhow::{Context, Result, bail};
use oci_client::manifest::OciImageManifest;

use super::Target;
use super::publish::{Member, index_step, push_image_index, pushed_image};
use crate::catalog::EeCatalog;
use crate::config::{Config, EeConfig, Registry};
use crate::oci::{self, OciClient};
use crate::platform::Platform;
use crate::report::Report;
use crate::ui;
use crate::workspace;

/// Push the index over `platforms` for the EE configured at `root`. Each
/// image's platform is checked against its image config, and its catalog is
/// read back from its referrer for the index annotations and catalog.
pub async fn publish_index_from_registry(
    config: &Config,
    root: &Path,
    registry: &Registry,
    tag: Option<&str>,
    platforms: &[Platform],
    dry_run: bool,
) -> Result<Report> {
    if platforms.is_empty() {
        bail!("no platforms: pass --platform or set [ee] platforms in apkg.toml");
    }
    let target = Target::resolve(config, root, Some(registry), tag)?;
    let mut report = Report::new("ee", target.image.clone());
    if dry_run {
        report.dry_run = true;
        for p in platforms {
            let image = target.image_with_tag(&target.platform_tag(p));
            report.commands.push(format!("read {image}"));
        }
        report.commands.push(index_step(&target, platforms.iter()));
        return Ok(report);
    }
    let client = OciClient::new(registry)?;
    let mut members = Vec::new();
    for p in platforms {
        members.push(read_member(&client, &config.ee, &target, p).await?);
    }
    let base = workspace::base_annotations(root, config, &workspace::now_rfc3339());
    let step = ui::step(format!("Pushing image index {}", target.image));
    report.published = push_image_index(&client, &config.ee, &base, &target, &members).await?;
    step.done_with(&format!("{} platforms", members.len()));
    Ok(report)
}

async fn read_member(
    client: &OciClient,
    ee: &EeConfig,
    target: &Target,
    platform: &Platform,
) -> Result<Member> {
    let tag = target.platform_tag(platform);
    let image = pushed_image(client, &target.repo, &tag)
        .await
        .with_context(|| {
            format!(
                "{} not found; publish it first with \
                 `apkg publish --platform {platform} --no-index`",
                target.image_with_tag(&tag)
            )
        })?;
    let raw = client
        .pull_manifest_by_digest(&target.repo, &image.digest)
        .await?;
    let manifest: OciImageManifest =
        serde_json::from_slice(&raw).context("parsing image manifest")?;
    let config = client
        .pull_blob(&target.repo, &manifest.config.digest)
        .await?;
    let actual = oci::config_platform(&config)?;
    if actual != *platform {
        bail!("{} is built for {actual}, not {platform}", image.reference);
    }
    let catalog = read_catalog(client, ee, &target.repo, &image.digest).await?;
    if catalog.is_none() {
        tracing::warn!("{} has no catalog referrer", image.reference);
    }
    Ok(Member {
        platform: platform.clone(),
        image,
        catalog,
    })
}

/// The newest catalog referrer of `digest`, if any.
async fn read_catalog(
    client: &OciClient,
    ee: &EeConfig,
    repo: &str,
    digest: &str,
) -> Result<Option<EeCatalog>> {
    let found = client
        .discover(repo, digest, &ee.catalog_artifact_type)
        .await?;
    // Newest by creation annotation; a re-publish adds a referrer.
    let created = |e: &oci_client::manifest::ImageIndexEntry| {
        e.annotations
            .as_ref()
            .and_then(|a| a.get("org.opencontainers.image.created").cloned())
            .unwrap_or_default()
    };
    let Some(entry) = found.iter().max_by_key(|e| created(e)) else {
        return Ok(None);
    };
    let raw = client.pull_manifest_by_digest(repo, &entry.digest).await?;
    let manifest: OciImageManifest =
        serde_json::from_slice(&raw).context("parsing catalog manifest")?;
    let Some(layer) = manifest.layers.first() else {
        return Ok(None);
    };
    let data = client.pull_blob(repo, &layer.digest).await?;
    let catalog = serde_json::from_slice(&data).context("parsing catalog referrer")?;
    Ok(Some(catalog))
}
