//! Pulling one collection artifact, and installing a resolved collection.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use oci_client::manifest::{OciDescriptor, OciImageManifest};

use super::archive::Archive;
use super::cache::{self, Cache};
use super::report::Item;
use super::resolve::{Fetched, Node};
use super::{Options, extract, local, pyreqs, wheel};
use crate::config::CollectionConfig;
use crate::oci::{OciClient, RawManifest};
use crate::ui;

/// Settings shared by every collection in one run.
pub struct Ctx<'a> {
    pub opts: &'a Options,
    pub cache: &'a Cache,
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

/// Download (or take from the cache) and verify the collection tarball
/// behind `manifest`.
pub async fn fetch(
    client: &OciClient,
    cfg: &CollectionConfig,
    cache: &Cache,
    repo: &str,
    reference: String,
    manifest: &RawManifest,
) -> Result<Fetched> {
    let parsed = parse(manifest).context("not an OCI image manifest")?;
    let layer = layer(cfg, &parsed).with_context(|| {
        format!(
            "{reference} is not a collection artifact (no {} layer)",
            cfg.layer_media_type
        )
    })?;
    let bytes = fetch_blob(client, repo, &layer.digest, cache, &reference).await?;
    let archive = Archive::from_bytes(&bytes).with_context(|| format!("reading {reference}"))?;
    Ok(Fetched {
        reference,
        digest: manifest.digest.clone(),
        layer_digest: layer.digest.clone(),
        archive,
        mutable: false,
        extras: Vec::new(),
    })
}

/// Install one resolved collection into `-p` and/or build its wheel.
/// Returns the report item and the wheel's path (when one was built).
pub fn install(ctx: &Ctx<'_>, node: &Node) -> Result<(Item, Option<PathBuf>)> {
    if let Some(dir) = &node.fetched.archive.local {
        return install_editable(ctx, node, dir);
    }
    let f = &node.fetched;
    let archive = &f.archive;
    let opts = ctx.opts;
    let mut item = Item::collection(&f.reference, &f.digest);
    let version = node.version.to_string();
    item.name = archive.fqcn();
    item.version = Some(version.clone());
    item.dependencies = archive.info.dependencies.clone();
    item.required_by = node.required_by();
    for s in &archive.skipped {
        item.warnings.push(format!(
            "{s}: link to a directory or outside the collection; skipped"
        ));
    }
    let dest = opts
        .collections_path
        .as_ref()
        .map(|dir| extract::destination(dir, &archive.info.namespace, &archive.info.name));

    if opts.dry_run {
        item.action = "would install".into();
        item.path = dest.map(|d| d.display().to_string());
        return Ok((item, None));
    }

    item.action = "installed".into();
    if let Some(dest) = dest {
        let step = ui::step(format!("Installing {} {version}", item.name));
        let detail = match extract::install(archive, &dest, opts.force)? {
            extract::Outcome::Installed => "installed".to_owned(),
            extract::Outcome::Replaced(old) => format!("replaced {old}"),
            extract::Outcome::Unchanged => "already installed".to_owned(),
        };
        step.done_with(&detail);
        item.action = detail;
        item.path = Some(dest.display().to_string());
    }

    let mut wheel_path = None;
    if opts.wheel_dir.is_some() || opts.venv.is_some() {
        let step = ui::step(format!("Building wheel for {} {version}", item.name));
        let python = python_requirements(node)?;
        item.warnings.extend(python.warnings.iter().cloned());
        let source = wheel::Source {
            reference: f.reference.clone(),
            digest: f.digest.clone(),
        };
        let built = wheel::build(archive, &python, &source, &mut item.warnings)?;
        let cached = ctx.cache.wheel_path(&f.layer_digest, &built.file_name)?;
        // Rewrite only when the bytes differ: uv caches a local wheel by
        // path and modification time, so an untouched file is a cache hit.
        if std::fs::read(&cached).ok().as_deref() != Some(&built.bytes[..]) {
            cache::write_atomic(&cached, &built.bytes)?;
        }
        step.done_with(&built.file_name);
        item.requires = built.requires;
        item.python_source = python.source;
        if let Some(dir) = &opts.wheel_dir {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            let out = dir.join(&built.file_name);
            std::fs::copy(&cached, &out).with_context(|| format!("writing {}", out.display()))?;
            item.wheel = Some(out.display().to_string());
            if opts.collections_path.is_none() && opts.venv.is_none() {
                item.action = "wheel written".into();
            }
        }
        wheel_path = Some(cached);
    }
    Ok((item, wheel_path))
}

/// The collection's Python requirements plus those of the extras asked
/// for (`.[test]`). A missing extra is an error, since the user named it.
fn python_requirements(node: &Node) -> Result<pyreqs::PythonRequirements> {
    let archive = &node.fetched.archive;
    let mut python = pyreqs::extract(archive);
    for extra in &node.fetched.extras {
        let found = pyreqs::extra(archive, extra).with_context(|| {
            format!(
                "{}: no {extra}-requirements.txt, requirements-{extra}.txt or \
                 [project.optional-dependencies] {extra} for [{extra}]",
                archive.fqcn()
            )
        })?;
        python.warnings.extend(found.warnings);
        for r in found.requires {
            if !python.requires.contains(&r) {
                python.requires.push(r);
            }
        }
        let src = found.source.unwrap_or_default();
        python.source = Some(match python.source.take() {
            Some(s) => format!("{s}, {src}"),
            None => src,
        });
    }
    Ok(python)
}

/// Link a local checkout into `-p` and/or build its editable wheel.
fn install_editable(ctx: &Ctx<'_>, node: &Node, dir: &Path) -> Result<(Item, Option<PathBuf>)> {
    let archive = &node.fetched.archive;
    let info = &archive.info;
    let opts = ctx.opts;
    let version = node.version.to_string();
    let mut item = Item::collection(&node.fetched.reference, "");
    item.digest = None;
    item.name = archive.fqcn();
    item.version = Some(version.clone());
    item.dependencies = info.dependencies.clone();
    item.required_by = node.required_by();
    if opts.wheel_dir.is_some() {
        item.warnings
            .push("editable: no wheel written to --wheel-dir".into());
    }
    if opts.dry_run {
        item.action = "would link (editable)".into();
        return Ok((item, None));
    }
    item.action = "linked (editable)".into();
    if let Some(cols) = &opts.collections_path {
        let dest = extract::destination(cols, &info.namespace, &info.name);
        let step = ui::step(format!("Linking {} {version}", item.name));
        let detail = match local::link(dir, &dest, opts.force)? {
            extract::Outcome::Installed => "linked".to_owned(),
            extract::Outcome::Replaced(old) => format!("replaced {old}"),
            extract::Outcome::Unchanged => "already linked".to_owned(),
        };
        step.done_with(&detail);
        item.path = Some(dest.display().to_string());
    }
    let Some(venv) = &opts.venv else {
        return Ok((item, None));
    };
    let step = ui::step(format!(
        "Building editable wheel for {} {version}",
        item.name
    ));
    let entry = local::path_entry(dir, &info.namespace, &info.name, venv)?;
    let python = python_requirements(node)?;
    item.warnings.extend(python.warnings.iter().cloned());
    let source = wheel::Source {
        reference: node.fetched.reference.clone(),
        digest: node.fetched.digest.clone(),
    };
    let built = wheel::build_editable(
        archive,
        &python,
        &source,
        &entry.display().to_string(),
        &mut item.warnings,
    )?;
    let out = ctx.cache.root.join("editable").join(&built.file_name);
    cache::write_atomic(&out, &built.bytes)?;
    step.done_with(&built.file_name);
    item.requires = built.requires;
    item.python_source = python.source;
    Ok((item, Some(out)))
}

/// The blob from the cache, or downloaded, verified and cached.
async fn fetch_blob(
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
