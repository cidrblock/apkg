//! `apkg install`: pull collections and EEs from an OCI registry.
//!
//! * **EEs** are handed to `podman pull`.
//! * **Collections** are pulled natively, verified against their digest and
//!   cached (`~/.cache/apkg`). Their collection dependencies are resolved
//!   against registry tags ([`resolve`]). Each collection is then unpacked
//!   into a collections path (`-p`), written as a PEP 427 wheel
//!   (`--wheel-dir`), and/or installed into a virtualenv (`--venv`): all
//!   wheels in one `uv pip install`, which also installs every
//!   collection's Python requirements.
//!
//! See docs/src/content/docs/design/install.md for the design.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::config::{self, Config, Registry};
use crate::oci::OciClient;
use crate::runner::CommandSpec;
use crate::ui;

pub mod archive;
pub mod cache;
mod collection;
pub mod core;
pub mod extract;
pub mod local;
pub mod pyreqs;
mod report;
pub mod requirements;
pub mod resolve;
pub(crate) mod source;
pub mod system;
mod tarball;
pub mod target;
pub mod venv;
pub mod version;
pub mod wheel;

pub use report::{InstallReport, Item};

use cache::Cache;
use resolve::Fetch;
use resolve::Root;
use source::{Settings, Sources};
use target::Target;

/// How to install.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Unpack collections into `<dir>/ansible_collections/`.
    pub collections_path: Option<PathBuf>,
    /// Write synthesized collection wheels here.
    pub wheel_dir: Option<PathBuf>,
    /// Install collection wheels into this virtualenv.
    pub venv: Option<PathBuf>,
    /// Create `venv` if it does not exist (it was named with `--venv`).
    pub create_venv: bool,
    /// Install only the named collections, not their collection
    /// dependencies.
    pub no_deps: bool,
    /// Reinstall even if the same version is present.
    pub force: bool,
    /// Resolve (downloading into the cache) and report; install nothing.
    pub dry_run: bool,
    /// Plain HTTP / no TLS verification for full references.
    pub insecure: bool,
    /// `--server NAME|URL`: look collections up in this source only.
    pub server: Option<String>,
    /// How a missing virtualenv is created (`--python`,
    /// `--system-site-packages`).
    pub create: venv::Create,
    /// `--installer`.
    pub installer: venv::InstallerChoice,
    /// ansible-core requirement installed with the collections; `None`
    /// with `--ansible-core none`.
    pub ansible_core: Option<String>,
    /// More requirements for the same install (`--with`, `--seed`).
    pub with: Vec<String>,
    /// Check declared system packages with bindep after installing.
    pub system_check: bool,
    /// `--isolation`: keep collections outside the destination from
    /// shadowing the installed ones.
    pub isolation: crate::isolation::Mode,
}

/// Install every target. `registry` is the configured registry, needed for
/// the `ns.name` and `ee:name` shorthands and for dependencies.
pub async fn install(
    config: &Config,
    registry: Option<&Registry>,
    targets: &[Target],
    opts: &Options,
    cache: &Cache,
) -> Result<InstallReport> {
    if targets.is_empty() {
        bail!("name at least one collection or EE to install, or pass -r FILE or -e DIR");
    }
    let mut report = InstallReport {
        dry_run: opts.dry_run,
        ..InstallReport::default()
    };
    let cwd = std::env::current_dir().context("finding the current directory")?;
    let ansible = crate::galaxy::ansible_cfg::Inputs::from_env(&cwd)?;
    let settings = Settings {
        config,
        cache,
        registry,
        server: opts.server.as_deref(),
        ansible: &ansible,
    };
    let mut src = Sources::new(&settings)?;
    let mut roots = Vec::new();
    for target in targets {
        let root = classify(
            config,
            registry,
            target,
            opts,
            &settings,
            &mut src,
            &mut report,
        )
        .await
        .with_context(|| format!("installing {}", target.label()))?;
        roots.extend(root);
    }
    if roots.is_empty() {
        return Ok(report);
    }
    let resolution = resolve::resolve(&src, roots, !opts.no_deps).await?;
    report.not_followed = resolution.not_followed.clone();
    let dest = isolation_dest(opts);
    let cfg_action = match dest {
        Some(d) => crate::isolation::preflight(opts.isolation, &ansible, &cwd, d, opts.dry_run)?,
        None => None,
    };
    install_collections(opts, cache, &resolution.nodes, &mut report)?;
    if let Some(d) = dest
        && opts.isolation != crate::isolation::Mode::None
    {
        // Read the config again: --isolation cfg may have just changed it.
        let fresh;
        let ansible = if cfg_action.is_some() && !opts.dry_run {
            fresh = crate::galaxy::ansible_cfg::Inputs::from_env(&cwd)?;
            &fresh
        } else {
            &ansible
        };
        // Everything at the destination, editable wheels included.
        let location = match d {
            crate::isolation::Dest::Venv(v) => crate::inventory::Location::Venv(v.to_path_buf()),
            crate::isolation::Dest::CollectionsPath(p) => {
                crate::inventory::Location::CollectionsPath(p.to_path_buf())
            }
        };
        let mut installed = crate::inventory::Inventory::scan(location)
            .map(|inv| inv.versions())
            .unwrap_or_default();
        for n in &resolution.nodes {
            installed.insert(n.fqcn(), n.version.to_string());
        }
        let mut iso = crate::isolation::check(opts.isolation, ansible, &cwd, d, &installed);
        iso.ansible_cfg = cfg_action;
        report.isolation = Some(iso);
    }
    Ok(report)
}

/// Pull an EE right away; return a collection as a resolution root.
async fn classify(
    config: &Config,
    registry: Option<&Registry>,
    target: &Target,
    opts: &Options,
    settings: &Settings<'_>,
    src: &mut Sources<'_>,
    report: &mut InstallReport,
) -> Result<Option<Root>> {
    match target {
        Target::Ee { name, tag } => {
            let reg = configured(registry, target)?;
            let repo = config::expand(&config.registry.ee_path, &[("name", name)])?;
            report
                .items
                .push(pull_ee(&reg.reference(&repo, tag), reg.insecure, opts)?);
            Ok(None)
        }
        Target::Collection {
            namespace,
            name,
            spec,
        } => {
            need_collection_mode(opts)?;
            Ok(Some(Root::Named {
                namespace: namespace.clone(),
                name: name.clone(),
                spec: spec.clone(),
            }))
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
                report
                    .items
                    .push(pull_ee(&target.label(), reg.insecure, opts)?);
                return Ok(None);
            }
            need_collection_mode(opts)?;
            let fetched = collection::fetch(
                &client,
                &config.collection,
                settings.cache,
                repo,
                target.label(),
                &manifest,
            )
            .await?;
            src.learn_fallback(&reg, repo, &fetched)?;
            Ok(Some(Root::Pinned(Box::new(fetched))))
        }
        Target::Dir { dir, extras } => {
            need_collection_mode(opts)?;
            Ok(Some(Root::Pinned(Box::new(local::snapshot(dir, extras)?))))
        }
        Target::Editable { dir, extras } => {
            if opts.collections_path.is_none() && opts.venv.is_none() {
                bail!(
                    "an editable install needs --venv <dir> or -p <dir> \
                     (a wheel of a live checkout cannot be written with --wheel-dir)"
                );
            }
            Ok(Some(Root::Pinned(Box::new(local::fetched(dir, extras)?))))
        }
        Target::FromSource {
            source,
            namespace,
            name,
            spec,
        } => {
            need_collection_mode(opts)?;
            let only = src.named(settings, source)?;
            let fetched = only.fetch(namespace, name, spec).await?;
            Ok(Some(Root::Pinned(Box::new(fetched))))
        }
        Target::Url(url) => {
            need_collection_mode(opts)?;
            let f = tarball::from_url(url, settings.cache).await?;
            report.warnings.push(format!(
                "{url}: no published digest to check a URL download against"
            ));
            Ok(Some(Root::Pinned(Box::new(f))))
        }
        Target::Tarball(path) => {
            need_collection_mode(opts)?;
            Ok(Some(Root::Pinned(Box::new(tarball::from_file(path)?))))
        }
    }
}

/// Unpack / build wheels for every resolved collection, then install the
/// wheels into the virtualenv in one go.
fn install_collections(
    opts: &Options,
    cache: &Cache,
    nodes: &[resolve::Node],
    report: &mut InstallReport,
) -> Result<()> {
    let installer = venv::Installer::select(opts.installer)?;
    // The venv exists before any collection is handled: editable installs
    // link into it.
    let py = match &opts.venv {
        Some(venv) if !opts.dry_run => Some(venv::prepare(
            &installer,
            venv,
            opts.create_venv,
            &opts.create,
        )?),
        _ => None,
    };
    let ctx = collection::Ctx { opts, cache };
    let mut wheels = Vec::new();
    let mut reinstall = Vec::new();
    for node in nodes {
        let (item, wheel) = collection::install(&ctx, node)
            .with_context(|| format!("installing {} {}", node.fqcn(), node.version))?;
        if let Some(w) = wheel {
            wheels.push(w);
            let a = &node.fetched.archive.info;
            // A checkout or tarball may have changed without a version
            // bump: always reinstall it.
            if opts.force || node.fetched.mutable {
                reinstall.push(wheel::distribution_name(&a.namespace, &a.name));
            }
        }
        report.items.push(item);
    }
    if opts.system_check && !opts.dry_run {
        system_check(&installer, nodes, report);
    }
    let Some(venv) = &opts.venv else {
        return Ok(());
    };
    let extra: Vec<String> = opts
        .ansible_core
        .iter()
        .chain(&opts.with)
        .cloned()
        .collect();
    report.venv = Some(venv.display().to_string());
    report.installer = Some(installer.name().to_owned());
    let Some(py) = py else {
        let py = venv::python(venv);
        let cmd = venv::install_command(&installer, &py, &[], &[], &[]);
        let mut shown = format!("{} <{} wheels>", cmd.display(), nodes.len());
        for e in &extra {
            shown.push_str(&format!(" '{e}'"));
        }
        report.command = Some(shown);
        return Ok(());
    };
    let cmd = venv::install_command(&installer, &py, &wheels, &reinstall, &extra);
    let step = ui::step(format!(
        "Installing {} into {}",
        plural(wheels.len(), "collection"),
        venv.display()
    ));
    cmd.run()?;
    step.done_with(installer.name());
    report.ansible_core = venv::show_command(&installer, &py, "ansible-core")
        .probe()
        .filter(|(ok, _)| *ok)
        .and_then(|(_, text)| venv::parse_show_version(&text));
    Ok(())
}

/// Where ansible-core has to find this install's collections: the venv,
/// else the `-p` directory. `--wheel-dir` alone installs nothing.
fn isolation_dest(opts: &Options) -> Option<crate::isolation::Dest<'_>> {
    use crate::isolation::Dest;
    opts.venv
        .as_deref()
        .map(Dest::Venv)
        .or_else(|| opts.collections_path.as_deref().map(Dest::CollectionsPath))
}

/// Check the system packages the installed collections declare.
fn system_check(installer: &venv::Installer, nodes: &[resolve::Node], report: &mut InstallReport) {
    let mut lines = Vec::new();
    let mut declared_by = Vec::new();
    for node in nodes {
        if let Some(found) = system::declared(&node.fetched.archive) {
            declared_by.push(node.fqcn());
            for l in found {
                if !lines.contains(&l) {
                    lines.push(l);
                }
            }
        }
    }
    if !declared_by.is_empty() {
        report.system = Some(system::check(installer, declared_by, &lines));
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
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

/// Collections need somewhere to go.
fn need_collection_mode(opts: &Options) -> Result<()> {
    if opts.collections_path.is_none() && opts.wheel_dir.is_none() && opts.venv.is_none() {
        bail!(
            "choose where collections go: --venv <dir> installs them into a virtualenv \
             (default: $VIRTUAL_ENV, or ./.venv if it exists); -p <dir> unpacks them into \
             <dir>/ansible_collections; --wheel-dir <dir> writes wheels for pip or uv"
        );
    }
    Ok(())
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
