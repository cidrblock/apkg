//! Collections: `galaxy.yml`, built with ansible-galaxy, published to OCI
//! registries and/or Galaxy servers (Galaxy, Automation Hub).

use std::path::Path;

use anyhow::{Context, Result};

use super::{BuildOptions, Content, ContentType, PublishOptions};
use crate::collection::GalaxyTarget;
use crate::detect::{self, CollectionProject, Project};
use crate::report::Report;
use crate::workspace::{self, Workspace};

pub static COLLECTION: ContentType = ContentType {
    id: "collection",
    plural: "collections",
    short_plural: "collections",
    manifests: detect::GALAXY_FILES,
    tool: "ansible-galaxy",
    multi_platform: false,
    galaxy: true,
    parse,
};

fn parse(root: &Path, file: String) -> Result<Project> {
    let text = detect::read(root, &file)?;
    let galaxy = detect::parse_galaxy(&text).with_context(|| format!("parsing {file}"))?;
    Ok(Project::Collection(CollectionProject {
        root: root.to_owned(),
        file,
        galaxy,
    }))
}

impl Content for CollectionProject {
    fn content_type(&self) -> &'static ContentType {
        &COLLECTION
    }

    fn build(&self, ws: &Workspace, _opts: &BuildOptions) -> Result<Report> {
        let tarball = crate::collection::build(ws, self)?;
        let info = &tarball.info;
        let mut report = Report::new(
            COLLECTION.id,
            format!("{}.{}:{}", info.namespace, info.name, info.version),
        );
        report.local = Some(tarball.path.display().to_string());
        report.catalog = Some(
            ws.out_dir()
                .join(workspace::CATALOG_FILE)
                .display()
                .to_string(),
        );
        Ok(report)
    }

    fn publish(&self, ws: &Workspace, opts: &PublishOptions<'_>) -> Result<Report> {
        // --server alone targets Galaxy only; with an explicit --registry it
        // targets both.
        let galaxy = opts
            .server
            .as_deref()
            .map(|name| -> Result<GalaxyTarget> {
                let inputs = crate::galaxy::ansible_cfg::Inputs::from_env(&ws.root)?;
                Ok(GalaxyTarget {
                    server: crate::galaxy::ansible_cfg::select(&inputs, name)?,
                    wait: opts.wait,
                    timeout: opts.import_timeout,
                })
            })
            .transpose()?;
        let to_registry = galaxy.is_none() || opts.registry_flag;
        let registry = to_registry.then(opts.registry).transpose()?;
        let tarball = crate::collection::build(ws, self)?;
        let mut report = match &registry {
            Some(r) => opts.rt.block_on(crate::collection::publish(
                ws,
                &tarball,
                r,
                opts.tag.as_deref(),
                opts.dry_run,
            ))?,
            None => {
                let mut r = Report::new(
                    COLLECTION.id,
                    format!(
                        "{}.{} {}",
                        tarball.info.namespace, tarball.info.name, tarball.info.version
                    ),
                );
                r.local = Some(tarball.path.display().to_string());
                r
            }
        };
        if let Some(g) = &galaxy {
            opts.rt.block_on(crate::collection::publish_galaxy(
                &tarball,
                g,
                opts.dry_run,
                &mut report,
            ))?;
        }
        Ok(report)
    }
}
