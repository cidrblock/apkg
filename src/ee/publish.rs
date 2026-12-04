//! Publishing EEs: push each image, attach its catalog, and for
//! multi-platform builds push the image index with its own catalog.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{
    BuiltEe, Target, catalog_referrer, index_annotations, index_catalog_referrer, push_command,
};
use crate::catalog::{self, EeCatalog};
use crate::config::{EeConfig, Registry};
use crate::oci::{self, INDEX_MEDIA_TYPE, MANIFEST_MEDIA_TYPE, OciClient, Pushed};
use crate::platform::Platform;
use crate::report::{Published, Report};
use crate::ui;
use crate::workspace::{self, Workspace};

/// One platform image that goes into an index.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub platform: Platform,
    pub image: Pushed,
    pub catalog: Option<EeCatalog>,
}

/// Push the image(s), then attach catalogs as summary annotations and/or
/// referrers per `[ee] catalog`. A multi-platform build also pushes the
/// image index under the target tag unless `index` is false; each platform
/// is then only at `<tag>-<arch>` for `apkg index` to join later. With
/// `dry_run`, only describe the steps.
pub async fn publish(
    ws: &Workspace,
    built: &BuiltEe,
    registry: &Registry,
    dry_run: bool,
    index: bool,
) -> Result<Report> {
    let target = &built.target;
    let ee = &ws.config.ee;
    let mut report = Report::new("ee", target.image.clone());
    built.describe(&mut report);
    let push_index = built.multi_platform() && index;

    if dry_run {
        report.dry_run = true;
        for img in &built.images {
            let push = push_command(&img.image, registry.insecure);
            report.commands.push(push.display());
            if img.catalog.is_some() && ee.catalog.annotations() {
                let line = format!("annotate {} with catalog summary", img.image);
                report.commands.push(line);
            }
            if img.catalog.is_some() && ee.catalog.referrer() {
                let line = format!("push catalog referrer for {}", img.image);
                report.commands.push(line);
            }
        }
        if push_index {
            let platforms = built.images.iter().filter_map(|i| i.platform.as_ref());
            report.commands.push(index_step(target, platforms));
        }
        return Ok(report);
    }

    let client = OciClient::new(registry)?;
    let mut members = Vec::new();
    for img in &built.images {
        let step = ui::step(format!("Pushing {}", img.image));
        push_command(&img.image, registry.insecure).run()?;
        let platform = img.platform.as_ref();
        let catalog = img.catalog.as_ref();
        let (pushed, published) =
            finish_image(&client, ee, &target.repo, &img.tag, catalog, platform).await?;
        step.done_with(&attached(&pushed, &published));
        report.published.extend(published);
        if let Some(p) = platform {
            members.push(Member {
                platform: p.clone(),
                image: pushed,
                catalog: img.catalog.clone(),
            });
        }
    }
    if push_index {
        let step = ui::step(format!("Pushing image index {}", target.image));
        let base = ws.base_annotations(&workspace::now_rfc3339());
        let published = push_image_index(&client, ee, &base, target, &members).await?;
        step.done_with(&format!("{} platforms", members.len()));
        report.published.extend(published);
    }
    Ok(report)
}

/// Progress detail for a pushed image: short digest, plus "catalog
/// attached" when a catalog referrer was pushed.
fn attached(image: &Pushed, published: &[Published]) -> String {
    let short = short_digest(&image.digest);
    if published.iter().any(|p| p.role == "catalog") {
        format!("{short} · catalog attached")
    } else {
        short.to_owned()
    }
}

/// `sha256:` plus the first 12 hex digits.
pub fn short_digest(digest: &str) -> &str {
    digest.get(..19).unwrap_or(digest)
}

/// Dry-run description of the index push.
pub(super) fn index_step<'a>(
    target: &Target,
    platforms: impl Iterator<Item = &'a Platform>,
) -> String {
    let list: Vec<String> = platforms.map(ToString::to_string).collect();
    format!("push image index {} for {}", target.image, list.join(", "))
}

/// Annotate the pushed image at `repo:tag` and attach its catalog referrer.
async fn finish_image(
    client: &OciClient,
    ee: &EeConfig,
    repo: &str,
    tag: &str,
    catalog: Option<&EeCatalog>,
    platform: Option<&Platform>,
) -> Result<(Pushed, Vec<Published>)> {
    let label = |p: Published| match platform {
        Some(pl) => p.with_platform(pl.to_string()),
        None => p,
    };
    let mut image = pushed_image(client, repo, tag).await?;
    if let Some(c) = catalog.filter(|_| ee.catalog.annotations()) {
        let summary =
            catalog::summary_annotations(c, &ee.annotation_prefix, ee.max_collections_annotation);
        image = client.annotate(repo, tag, &summary).await?;
    }
    let mut out = vec![label(Published::from_pushed("image", &image))];
    if let Some(c) = catalog.filter(|_| ee.catalog.referrer()) {
        let now = workspace::now_rfc3339();
        let artifact = catalog_referrer(c, ee, image.descriptor(), &now)?;
        let pushed = client.push_artifact(repo, None, &artifact).await?;
        out.push(label(Published::from_pushed("catalog", &pushed)));
    }
    Ok((image, out))
}

/// Push the image index over `members` under the target tag and attach the
/// combined catalog referrer to it.
pub(super) async fn push_image_index(
    client: &OciClient,
    ee: &EeConfig,
    base: &BTreeMap<String, String>,
    target: &Target,
    members: &[Member],
) -> Result<Vec<Published>> {
    let platforms: Vec<Platform> = members.iter().map(|m| m.platform.clone()).collect();
    let summary = members
        .first()
        .and_then(|m| m.catalog.as_ref())
        .filter(|_| ee.catalog.annotations());
    let annotations = index_annotations(ee, target, base, &platforms, summary);
    let entries: Vec<(Platform, Pushed)> = members
        .iter()
        .map(|m| (m.platform.clone(), m.image.clone()))
        .collect();
    let bytes = oci::image_index(&entries, &annotations)?;
    let index = client
        .push_manifest(&target.repo, &target.tag, bytes, INDEX_MEDIA_TYPE)
        .await?;
    let mut out = vec![Published::from_pushed("index", &index)];
    let catalogs: Vec<(Platform, EeCatalog)> = members
        .iter()
        .filter_map(|m| m.catalog.clone().map(|c| (m.platform.clone(), c)))
        .collect();
    if ee.catalog.referrer() && !catalogs.is_empty() {
        let now = workspace::now_rfc3339();
        let artifact = index_catalog_referrer(&catalogs, ee, index.descriptor(), &now)?;
        let pushed = client.push_artifact(&target.repo, None, &artifact).await?;
        out.push(Published::from_pushed("catalog", &pushed));
    }
    Ok(out)
}

/// The manifest the registry now holds for `repo:tag`.
pub(super) async fn pushed_image(client: &OciClient, repo: &str, tag: &str) -> Result<Pushed> {
    let bytes = client.pull_manifest_raw(repo, tag).await?;
    Ok(Pushed::new(
        &client.registry.host,
        &client.registry.repository(repo),
        Some(tag),
        MANIFEST_MEDIA_TYPE,
        &bytes,
    ))
}
