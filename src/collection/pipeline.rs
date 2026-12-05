//! `build` and `publish` for collections.

use anyhow::{Result, bail};

use super::{Tarball, artifact};
use crate::config::{self, Config, Registry};
use crate::detect::CollectionProject;
use crate::oci::OciClient;
use crate::report::{Published, Report};
use crate::ui;
use crate::workspace::{self, OUT_DIR, Workspace};

/// Build the tarball into `.apkg-out` and write `catalog.json`.
pub fn build(ws: &Workspace, project: &CollectionProject) -> Result<Tarball> {
    let out = ws.ensure_out_dir()?;
    let stage_dir = out.join(super::stage::STAGE_DIR);
    super::stage(&ws.root, &stage_dir)?;
    let step = ui::step(format!(
        "Building collection {}.{} {}",
        project.galaxy.namespace, project.galaxy.name, project.galaxy.version
    ));
    let stage_rel = format!("{OUT_DIR}/{}", super::stage::STAGE_DIR);
    let result = ws
        .tool(
            "ansible-galaxy",
            &[
                "collection",
                "build",
                &stage_rel,
                "--force",
                "--output-path",
                OUT_DIR,
            ],
        )
        .run();
    workspace::remove_dir_if_exists(&stage_dir)?;
    result?;
    let path = out.join(project.galaxy.tarball_name());
    if !path.is_file() {
        bail!("ansible-galaxy did not produce {}", path.display());
    }
    let tarball = Tarball::read(&path)?;
    ws.write_catalog(&tarball.catalog(&workspace::now_rfc3339()))?;
    step.done_with(&project.galaxy.tarball_name());
    Ok(tarball)
}

/// Repository path (without registry prefix) for a collection.
pub fn repository(cfg: &Config, namespace: &str, name: &str) -> Result<String> {
    config::expand(
        &cfg.registry.collection_path,
        &[("namespace", namespace), ("name", name)],
    )
}

/// Where and how to publish to a Galaxy server.
pub struct GalaxyTarget {
    pub server: crate::galaxy::Server,
    /// Follow the import task to the end (the default).
    pub wait: bool,
    pub timeout: std::time::Duration,
}

/// Upload a built tarball to a Galaxy server (galaxy.ansible.com,
/// Automation Hub, Galaxy NG) and, unless `wait` is off, follow the import
/// until the server accepts or rejects it. Adds to `report`.
pub async fn publish_galaxy(
    tarball: &Tarball,
    target: &GalaxyTarget,
    dry_run: bool,
    report: &mut Report,
) -> Result<()> {
    let fqcn = format!(
        "{}.{} {}",
        tarball.info.namespace, tarball.info.name, tarball.info.version
    );
    let where_ = format!(
        "galaxy server '{}' ({})",
        target.server.name, target.server.url
    );
    let digest = crate::oci::sha256_digest(&tarball.bytes);
    if dry_run {
        report.dry_run = true;
        report
            .commands
            .push(format!("upload {} to {where_}", tarball.file_name()));
        return Ok(());
    }
    let client = crate::galaxy::Client::new(target.server.clone())?;
    let step = ui::step(format!("Uploading {fqcn} to {}", target.server.host()));
    let task = client
        .upload(&tarball.file_name(), tarball.bytes.clone())
        .await?;
    step.done();
    if target.wait {
        let step = ui::step(format!(
            "Waiting for {} to import {fqcn}",
            target.server.host()
        ));
        let warnings = client.wait_import(&task, target.timeout).await?;
        step.done();
        report.warnings.extend(warnings);
    } else {
        report
            .warnings
            .push(format!("not waiting for the import; follow it at {task}"));
    }
    report.published.push(Published::new(
        "galaxy",
        format!("{} {fqcn}", target.server.host()),
        digest,
    ));
    Ok(())
}

/// Push a built tarball as an OCI artifact. With `dry_run`, describe the
/// push without contacting the registry.
pub async fn publish(
    ws: &Workspace,
    tarball: &Tarball,
    registry: &Registry,
    tag: Option<&str>,
    dry_run: bool,
) -> Result<Report> {
    let repo = repository(&ws.config, &tarball.info.namespace, &tarball.info.name)?;
    let tag = tag.map(workspace::oci_tag).unwrap_or_else(|| tarball.tag());
    let base = ws.base_annotations(&workspace::now_rfc3339());
    let artifact = artifact(tarball, &ws.config.collection, &base);
    let (_, bytes) = artifact.manifest()?;
    let reference = registry.reference(&repo, &tag);
    let mut report = Report::new("collection", reference.clone());
    report.local = Some(tarball.path.display().to_string());
    if dry_run {
        report.dry_run = true;
        report.manifest = Some(serde_json::from_slice(&bytes)?);
        return Ok(report);
    }
    let step = ui::step(format!("Pushing {reference}"));
    let client = OciClient::new(registry)?;
    let pushed = client.push_artifact(&repo, Some(&tag), &artifact).await?;
    step.done_with(crate::ee::short_digest(&pushed.digest));
    report
        .published
        .push(Published::from_pushed("artifact", &pushed));
    Ok(report)
}
