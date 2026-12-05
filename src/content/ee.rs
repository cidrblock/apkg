//! Execution environments: `execution-environment.yml`, built with
//! ansible-builder + podman, published as OCI images.

use std::path::Path;

use anyhow::{Context, Result};

use super::{BuildOptions, Content, ContentType, PublishOptions};
use crate::detect::{self, EeProject, Project};
use crate::report::Report;
use crate::workspace::Workspace;

pub static EE: ContentType = ContentType {
    id: "ee",
    plural: "execution environments",
    short_plural: "EEs",
    manifests: detect::EE_FILES,
    tool: "ansible-builder",
    multi_platform: true,
    galaxy: false,
    parse,
};

fn parse(root: &Path, file: String) -> Result<Project> {
    let text = detect::read(root, &file)?;
    let definition = detect::parse_ee(&text).with_context(|| format!("parsing {file}"))?;
    Ok(Project::Ee(EeProject {
        root: root.to_owned(),
        file,
        definition,
    }))
}

impl Content for EeProject {
    fn content_type(&self) -> &'static ContentType {
        &EE
    }

    fn build(&self, ws: &Workspace, opts: &BuildOptions) -> Result<Report> {
        let built = crate::ee::build(
            ws,
            self,
            opts.registry.as_ref(),
            opts.tag.as_deref(),
            &opts.platforms,
            opts.introspect,
            opts.keep_build_dir,
        )?;
        let mut report = Report::new(EE.id, built.target.image.clone());
        built.describe(&mut report);
        Ok(report)
    }

    fn publish(&self, ws: &Workspace, opts: &PublishOptions<'_>) -> Result<Report> {
        let registry = (opts.registry)()?;
        let built = crate::ee::build(
            ws,
            self,
            Some(&registry),
            opts.tag.as_deref(),
            &opts.platforms,
            opts.introspect,
            opts.keep_build_dir,
        )?;
        opts.rt.block_on(crate::ee::publish(
            ws,
            &built,
            &registry,
            opts.dry_run,
            opts.index,
        ))
    }
}
