//! Installing one collection artifact.

use anyhow::{Context, Result, bail};
use oci_client::manifest::{OciDescriptor, OciImageManifest};

use super::archive::Archive;
use super::cache::{self, Cache};
use super::report::Item;
use super::{Options, extract, pyreqs, wheel};
use crate::config::CollectionConfig;
use crate::oci::{OciClient, RawManifest};
use crate::ui;

/// Settings shared by every collection in one run.
pub struct Ctx<'a> {
    pub cfg: &'a CollectionConfig,
    pub opts: &'a Options,
    pub cache: &'a Cache,
}

/// Where one collection comes from.
pub struct Source<'a> {
    pub client: &'a OciClient,
    pub repo: &'a str,
    pub reference: String,
    pub manifest: RawManifest,
    /// `(namespace, name)` the user asked for, checked against the archive.
    pub wanted: Option<(&'a str, &'a str)>,
}

fn parse(m: &RawManifest) -> Option<OciImageManifest> {
    if m.is_index() {
        return None;
    }
    serde_json::from_slice(&m.bytes).ok()
}

fn layer<'a>(cfg: &CollectionConfig, m: &'a OciImageManifest) -> Option<&'a OciDescriptor> {
    m.layers
        .iter()
        .find(|l| l.media_type == cfg.layer_media_type)
}

/// Whether a manifest is a collection artifact (has the tarball layer).
pub fn is_collection(cfg: &CollectionConfig, m: &RawManifest) -> bool {
    parse(m).is_some_and(|p| layer(cfg, &p).is_some())
}

pub async fn install(ctx: &Ctx<'_>, src: Source<'_>) -> Result<Item> {
    let reference = &src.reference;
    let parsed = parse(&src.manifest).context("not an OCI image manifest")?;
    let layer = layer(ctx.cfg, &parsed).with_context(|| {
        format!(
            "{reference} is not a collection artifact (no {} layer)",
            ctx.cfg.layer_media_type
        )
    })?;
    let mut item = Item::collection(reference, &src.manifest.digest);
    let opts = ctx.opts;

    if opts.dry_run {
        let annotations = parsed.annotations.clone().unwrap_or_default();
        item.version = annotations.get("org.opencontainers.image.version").cloned();
        if let Some((ns, n)) = src.wanted {
            item.name = format!("{ns}.{n}");
            if let Some(dir) = &opts.collections_path {
                item.path = Some(extract::destination(dir, ns, n).display().to_string());
            }
        }
        item.action = "would install".into();
        return Ok(item);
    }

    let bytes = fetch(src.client, src.repo, &layer.digest, ctx.cache, reference).await?;
    let archive = Archive::from_bytes(&bytes)?;
    if let Some((ns, n)) = src.wanted {
        if archive.info.namespace != ns || archive.info.name != n {
            bail!("{reference} contains {}, not {ns}.{n}", archive.fqcn());
        }
    }
    let version = archive.info.version.clone();
    item.name = archive.fqcn();
    item.version = Some(version.clone());
    item.dependencies = archive.info.dependencies.clone();
    for s in &archive.skipped {
        item.warnings.push(format!(
            "{s}: link to a directory or outside the collection; skipped"
        ));
    }

    if let Some(dir) = &opts.collections_path {
        let dest = extract::destination(dir, &archive.info.namespace, &archive.info.name);
        let step = ui::step(format!("Installing {} {version}", item.name));
        let detail = match extract::install(&archive, &dest, opts.force)? {
            extract::Outcome::Installed => "installed".to_owned(),
            extract::Outcome::Replaced(old) => format!("replaced {old}"),
            extract::Outcome::Unchanged => "already installed".to_owned(),
        };
        step.done_with(&detail);
        item.action = detail;
        item.path = Some(dest.display().to_string());
    }

    if let Some(dir) = &opts.wheel_dir {
        let step = ui::step(format!("Building wheel for {} {version}", item.name));
        let python = pyreqs::extract(&archive);
        item.warnings.extend(python.warnings.iter().cloned());
        let source = wheel::Source {
            reference: reference.clone(),
            digest: src.manifest.digest.clone(),
        };
        let built = wheel::build(&archive, &python, &source, &mut item.warnings)?;
        let cached = ctx.cache.wheel_path(&layer.digest, &built.file_name)?;
        cache::write_atomic(&cached, &built.bytes)?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let out = dir.join(&built.file_name);
        std::fs::copy(&cached, &out).with_context(|| format!("writing {}", out.display()))?;
        step.done_with(&built.file_name);
        item.wheel = Some(out.display().to_string());
        item.requires = built.requires;
        item.python_source = python.source;
        if opts.collections_path.is_none() {
            item.action = "wheel written".into();
        }
    }
    Ok(item)
}

/// The blob from the cache, or downloaded, verified and cached.
async fn fetch(
    client: &OciClient,
    repo: &str,
    digest: &str,
    cache: &Cache,
    label: &str,
) -> Result<Vec<u8>> {
    if let Some(bytes) = cache.get_blob(digest)? {
        ui::step(format!("Downloading {label}")).done_with("cached");
        return Ok(bytes);
    }
    let step = ui::step(format!("Downloading {label}"));
    let bytes = client.pull_blob(repo, digest).await?;
    cache.put_blob(digest, &bytes)?;
    step.done_with(&human_size(bytes.len()));
    Ok(bytes)
}

fn human_size(n: usize) -> String {
    match n {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / f64::from(1 << 20)),
        n if n >= 1 << 10 => format!("{:.0} KB", n as f64 / f64::from(1 << 10)),
        n => format!("{n} B"),
    }
}
