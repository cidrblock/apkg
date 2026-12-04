//! `apkg install`: pull collections and EEs from an OCI registry.
//!
//! * **EEs** are handed to `podman pull`.
//! * **Collections** are pulled natively, verified against their digest and
//!   cached (`~/.cache/apkg`), then unpacked into a collections path (`-p`)
//!   and/or turned into a PEP 427 wheel (`--wheel-dir`) that pip or uv can
//!   install along with the collection's Python requirements.
//!
//! See docs/install.md for the design and the milestones still to come.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::config::{self, Config, Registry};
use crate::oci::OciClient;
use crate::runner::CommandSpec;
use crate::ui;

pub mod archive;
pub mod cache;
mod collection;
pub mod extract;
pub mod pyreqs;
mod report;
pub mod target;
pub mod version;
pub mod wheel;

pub use report::{InstallReport, Item};

use cache::Cache;
use target::Target;
use version::{VersionSpec, select_tag};

/// How to install.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Unpack collections into `<dir>/ansible_collections/`.
    pub collections_path: Option<PathBuf>,
    /// Write synthesized collection wheels here.
    pub wheel_dir: Option<PathBuf>,
    /// Reinstall even if the same version is present.
    pub force: bool,
    /// Resolve and report; download and write nothing.
    pub dry_run: bool,
    /// Plain HTTP / no TLS verification for full references.
    pub insecure: bool,
}

/// Install every target. `registry` is the configured registry, needed for
/// the `ns.name` and `ee:name` shorthands.
pub async fn install(
    config: &Config,
    registry: Option<&Registry>,
    targets: &[Target],
    opts: &Options,
    cache: &Cache,
) -> Result<InstallReport> {
    if targets.is_empty() {
        bail!("name at least one collection or EE to install");
    }
    let mut report = InstallReport {
        dry_run: opts.dry_run,
        items: Vec::new(),
    };
    for target in targets {
        let item = install_one(config, registry, target, opts, cache)
            .await
            .with_context(|| format!("installing {}", target.label()))?;
        report.items.push(item);
    }
    Ok(report)
}

fn configured<'a>(registry: Option<&'a Registry>, target: &Target) -> Result<&'a Registry> {
    registry.with_context(|| {
        format!(
            "{} needs a registry: pass --registry, set {}, or set [registry] url in apkg.toml",
            target.label(),
            config::ENV_REGISTRY
        )
    })
}

async fn install_one(
    config: &Config,
    registry: Option<&Registry>,
    target: &Target,
    opts: &Options,
    cache: &Cache,
) -> Result<Item> {
    let ctx = collection::Ctx {
        cfg: &config.collection,
        opts,
        cache,
    };
    match target {
        Target::Ee { name, tag } => {
            let reg = configured(registry, target)?;
            let repo = config::expand(&config.registry.ee_path, &[("name", name)])?;
            pull_ee(&reg.reference(&repo, tag), reg.insecure, opts)
        }
        Target::Collection {
            namespace,
            name,
            spec,
        } => {
            let reg = configured(registry, target)?;
            need_collection_mode(opts)?;
            let repo = crate::collection::repository(config, namespace, name)?;
            let client = OciClient::new(reg)?;
            let step = ui::step(format!("Resolving {}", target.label()));
            let tag = resolve_tag(&client, &repo, spec).await?;
            let manifest = client.pull_any_manifest(&repo, &tag).await?;
            step.done_with(&tag);
            let src = collection::Source {
                client: &client,
                repo: &repo,
                reference: reg.reference(&repo, &tag),
                manifest,
                wanted: Some((namespace.as_str(), name.as_str())),
            };
            collection::install(&ctx, src).await
        }
        Target::Reference { host, repo, tag } => {
            let same_host = registry.filter(|r| r.host == *host);
            let reg = Registry {
                host: host.clone(),
                prefix: None,
                insecure: opts.insecure || same_host.is_some_and(|r| r.insecure),
            };
            let client = OciClient::new(&reg)?;
            let step = ui::step(format!("Resolving {}", target.label()));
            let manifest = client.pull_any_manifest(repo, tag.as_str()).await?;
            let is_collection = collection::is_collection(&config.collection, &manifest);
            step.done_with(if is_collection { "collection" } else { "image" });
            if !is_collection {
                return pull_ee(&target.label(), reg.insecure, opts);
            }
            need_collection_mode(opts)?;
            let src = collection::Source {
                client: &client,
                repo,
                reference: target.label(),
                manifest,
                wanted: None,
            };
            collection::install(&ctx, src).await
        }
    }
}

/// Collections need a destination until virtualenv installs land.
fn need_collection_mode(opts: &Options) -> Result<()> {
    if opts.collections_path.is_none() && opts.wheel_dir.is_none() {
        bail!(
            "choose where collections go: -p <dir> unpacks them into <dir>/ansible_collections; \
             --wheel-dir <dir> writes wheels for pip or uv. Installing into a virtualenv \
             directly is not available yet"
        );
    }
    Ok(())
}

/// The tag to install for `spec`.
async fn resolve_tag(client: &OciClient, repo: &str, spec: &VersionSpec) -> Result<String> {
    if let VersionSpec::Exact(v) = spec {
        return Ok(crate::workspace::oci_tag(&v.to_string()));
    }
    let tags = client.list_tags(repo).await?;
    if let Some((tag, _)) = select_tag(&tags, spec) {
        return Ok(tag);
    }
    let mut versions: Vec<_> = tags
        .iter()
        .filter_map(|t| version::tag_version(t))
        .collect();
    versions.sort();
    let shown: Vec<String> = versions
        .iter()
        .rev()
        .take(10)
        .map(|v| v.to_string())
        .collect();
    if shown.is_empty() {
        bail!("no versions published");
    }
    bail!("no version matches {spec}; newest: {}", shown.join(", "))
}

/// `podman pull` for an EE.
fn pull_ee(image: &str, insecure: bool, opts: &Options) -> Result<Item> {
    let cmd = pull_command(image, insecure);
    let mut item = Item::ee(image);
    if opts.dry_run {
        item.action = "would pull".into();
        item.command = Some(cmd.display());
        return Ok(item);
    }
    let step = ui::step(format!("Pulling {image}"));
    let digest = cmd.output()?;
    step.done();
    item.image_id = digest.lines().last().map(|d| d.trim().to_owned());
    item.action = "pulled".into();
    Ok(item)
}

pub fn pull_command(image: &str, insecure: bool) -> CommandSpec {
    let mut cmd = CommandSpec::new(crate::runner::PODMAN).arg("pull");
    if insecure {
        cmd = cmd.arg("--tls-verify=false");
    }
    cmd.arg(image)
}

#[cfg(test)]
mod tests;
