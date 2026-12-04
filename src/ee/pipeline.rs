//! Running the EE pipeline: the side-effecting half of [`crate::ee`].

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};

use super::{
    CONTEXT_DIR, Target, build_annotations, build_command, catalog_referrer, create_args,
    introspect_command, push_command,
};
use crate::catalog::{self, EeCatalog};
use crate::config::Registry;
use crate::detect::EeProject;
use crate::oci::{OciClient, Pushed};
use crate::report::{Published, Report};
use crate::runner::HostFacts;
use crate::workspace::{self, Workspace};

/// A locally built EE image.
#[derive(Debug, Clone)]
pub struct BuiltEe {
    pub target: Target,
    pub catalog: Option<EeCatalog>,
    pub catalog_path: Option<PathBuf>,
}

/// Generate the build context, build the image on the host, and (unless
/// `introspect` is false) catalog its content into `.apkg-out/catalog.json`.
/// The intermediate context is removed unless `keep_context`.
pub fn build(
    ws: &Workspace,
    project: &EeProject,
    registry: Option<&Registry>,
    tag: Option<&str>,
    introspect_image: bool,
    keep_context: bool,
) -> Result<BuiltEe> {
    let target = Target::resolve(&ws.config, &ws.root, registry, tag)?;
    let context = ws.ensure_out_dir()?.join(CONTEXT_DIR);
    workspace::remove_dir_if_exists(&context)?;

    let args = create_args(&project.file);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    ws.tool("ansible-builder", &args).run()?;

    let annotations = build_annotations(
        &ws.config.ee,
        &target,
        &ws.base_annotations(&workspace::now_rfc3339()),
    );
    let built = build_command(&ws.root, &target, &annotations).run();
    if !keep_context {
        workspace::remove_dir_if_exists(&context)?;
    }
    built?;

    let (catalog, catalog_path) = if introspect_image {
        let catalog = introspect(&target.image, false)?;
        let path = ws.write_catalog(&catalog)?;
        (Some(catalog), Some(path))
    } else {
        (None, None)
    };
    Ok(BuiltEe {
        target,
        catalog,
        catalog_path,
    })
}

/// Run the embedded introspection script inside `image` and parse its
/// catalog. With `pull`, a missing image is pulled first.
pub fn introspect(image: &str, pull: bool) -> Result<EeCatalog> {
    let mut script = tempfile::Builder::new()
        .prefix("apkg-introspect-")
        .suffix(".py")
        .tempfile()
        .context("creating introspection script")?;
    script.write_all(catalog::INTROSPECT_PY.as_bytes())?;
    script.flush()?;
    make_world_readable(script.path())?;
    let stdout = introspect_command(image, script.path(), HostFacts::detect(), pull).output()?;
    catalog::parse_introspection(&stdout).with_context(|| format!("introspecting {image}"))
}

/// The EE's user is rarely the invoking user, so the mounted script must be
/// readable by everyone. It contains no secrets.
#[cfg(unix)]
fn make_world_readable(path: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_world_readable(_: &std::path::Path) -> Result<()> {
    Ok(())
}

/// Push the image, then attach the catalog as summary annotations and/or a
/// referrer per `[ee] catalog`. With `dry_run`, only describe the steps.
pub async fn publish(
    ws: &Workspace,
    built: &BuiltEe,
    registry: &Registry,
    dry_run: bool,
) -> Result<Report> {
    let target = &built.target;
    let mode = ws.config.ee.catalog;
    let mut report = Report::new("ee", target.image.clone());
    report.local = Some(target.image.clone());
    report.catalog = built.catalog_path.as_ref().map(|p| p.display().to_string());
    let push = push_command(&target.image, registry.insecure);
    if dry_run {
        report.dry_run = true;
        report.commands.push(push.display());
        if built.catalog.is_some() {
            if mode.annotations() {
                report
                    .commands
                    .push(format!("annotate {} with catalog summary", target.image));
            }
            if mode.referrer() {
                report
                    .commands
                    .push(format!("push catalog referrer for {}", target.image));
            }
        }
        return Ok(report);
    }

    push.run()?;
    let client = OciClient::new(registry)?;
    let mut image = pushed_image(&client, target).await?;

    if let Some(catalog) = &built.catalog {
        if mode.annotations() {
            let summary = catalog::summary_annotations(
                catalog,
                &ws.config.ee.annotation_prefix,
                ws.config.ee.max_collections_annotation,
            );
            image = client.annotate(&target.repo, &target.tag, &summary).await?;
        }
        report
            .published
            .push(Published::from_pushed("image", &image));
        if mode.referrer() {
            let artifact = catalog_referrer(
                catalog,
                &ws.config.ee,
                image.descriptor(),
                &workspace::now_rfc3339(),
            )?;
            let pushed = client.push_artifact(&target.repo, None, &artifact).await?;
            report
                .published
                .push(Published::from_pushed("catalog", &pushed));
        }
    } else {
        report
            .published
            .push(Published::from_pushed("image", &image));
    }
    Ok(report)
}

/// The manifest the registry now holds for the pushed tag.
async fn pushed_image(client: &OciClient, target: &Target) -> Result<Pushed> {
    let bytes = client.pull_manifest_raw(&target.repo, &target.tag).await?;
    Ok(Pushed::new(
        &client.registry.host,
        &client.registry.repository(&target.repo),
        Some(&target.tag),
        crate::oci::MANIFEST_MEDIA_TYPE,
        &bytes,
    ))
}
