//! Command-line interface and subcommand dispatch.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};

use crate::config::{self, Config, Registry, RuntimeMode};
use crate::detect::{self, Project};
use crate::platform::Platform;
use crate::report::Report;
use crate::runner::{self, HostFacts, Toolchain};
use crate::workspace::{self, Workspace};

#[derive(Debug, Parser)]
#[command(
    name = "apkg",
    version,
    about = "Build and publish Ansible execution environments and collections as OCI artifacts",
    after_help = "ansible-dev-environment's command line: `apkg ade --help` (or run this binary as `ade`)."
)]
pub struct Cli {
    /// More log output (-v info, -vv debug).
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Print results as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Build the project into .apkg-out/ (image or tarball plus catalog.json).
    Build(BuildArgs),
    /// Build, then push to the registry with Automation Portal metadata.
    Publish(PublishArgs),
    /// Print catalog.json for a local EE image or a collection tarball.
    Inspect(InspectArgs),
    /// Join EE images published per platform (`publish --no-index`) into one
    /// multi-platform image index.
    Index(IndexArgs),
    /// Check podman, rootless setup, toolchain image and registry credentials.
    Doctor(DoctorArgs),
    /// Install collections (Galaxy, Automation Hub, an OCI registry, local) and EEs.
    Install(InstallArgs),
    /// List the collections in a virtualenv or collections directory.
    List(LocationArgs),
    /// Show installed collections with their collection dependencies.
    Tree(TreeArgs),
    /// Check that installed collections' dependencies, ansible-core
    /// requirements and Python requirements are met.
    Check(CheckArgs),
    /// Remove collections from a virtualenv or collections directory.
    Uninstall(UninstallArgs),
    /// Replace this binary with the latest (or a given) GitHub release.
    SelfUpdate(SelfUpdateArgs),
}

/// Where `list`, `tree`, `check` and `uninstall` look.
#[derive(Debug, Args, Clone)]
pub struct LocationArgs {
    /// Virtualenv to look in. Default: $VIRTUAL_ENV, else ./.venv.
    #[arg(long, value_name = "DIR", conflicts_with = "collections_path")]
    pub venv: Option<PathBuf>,
    /// Collections directory to look in (holding ansible_collections/).
    #[arg(short = 'p', long = "collections-path", value_name = "DIR")]
    pub collections_path: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct TreeArgs {
    /// Start from these collections. Default: every collection nothing
    /// else depends on.
    #[arg(value_name = "NS.NAME")]
    pub collections: Vec<String>,
    #[command(flatten)]
    pub location: LocationArgs,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    #[command(flatten)]
    pub location: LocationArgs,
    /// Skip `pip check` of the virtualenv's Python packages.
    #[arg(long)]
    pub no_python: bool,
    /// Tool that runs `pip check`.
    #[arg(long, value_enum, default_value_t)]
    pub installer: crate::install::venv::InstallerChoice,
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// Collections to remove.
    #[arg(value_name = "NS.NAME", required = true)]
    pub collections: Vec<String>,
    #[command(flatten)]
    pub location: LocationArgs,
    /// Remove even when other installed collections depend on it.
    #[arg(long)]
    pub force: bool,
    /// Show what would be removed; change nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Tool that uninstalls from the virtualenv.
    #[arg(long, value_enum, default_value_t)]
    pub installer: crate::install::venv::InstallerChoice,
}

#[derive(Debug, Args, Clone)]
pub struct ProjectArgs {
    /// Project directory containing execution-environment.yml or galaxy.yml.
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    /// Tag for the EE image or collection artifact.
    #[arg(long)]
    pub tag: Option<String>,
    /// Where ansible-builder / ansible-galaxy run.
    #[arg(long, value_enum)]
    pub runtime: Option<RuntimeMode>,
    /// Toolchain image used by the container runtime.
    #[arg(long)]
    pub toolchain_image: Option<String>,
    /// Skip post-build introspection of EEs.
    #[arg(long)]
    pub no_introspect: bool,
    /// Keep intermediate build files in .apkg-out/.
    #[arg(long)]
    pub keep_build_dir: bool,
    /// EE target platform(s), e.g. linux/amd64,linux/arm64 (repeatable).
    /// Overrides `[ee] platforms`; non-native platforms need qemu binfmt.
    #[arg(long = "platform", value_name = "OS/ARCH")]
    pub platforms: Vec<String>,
}

#[derive(Debug, Args, Clone)]
pub struct RegistryArgs {
    /// Registry host with optional path prefix, e.g. registry.internal/platform.
    #[arg(long)]
    pub registry: Option<String>,
    /// Use plain HTTP and skip TLS verification.
    #[arg(long)]
    pub insecure: bool,
}

#[derive(Debug, Args)]
pub struct BuildArgs {
    #[command(flatten)]
    pub project: ProjectArgs,
    /// Registry used to name the EE image (optional for build).
    #[arg(long)]
    pub registry: Option<String>,
}

#[derive(Debug, Args)]
pub struct PublishArgs {
    #[command(flatten)]
    pub project: ProjectArgs,
    #[command(flatten)]
    pub registry: RegistryArgs,
    /// Build, then show what would be pushed without pushing.
    #[arg(long)]
    pub dry_run: bool,
    /// With platforms: push only the `<tag>-<arch>` images, not the index
    /// under `<tag>` (join them later with `apkg index`).
    #[arg(long)]
    pub no_index: bool,
    /// Collections: publish to a Galaxy server (galaxy.ansible.com,
    /// Automation Hub, Galaxy NG) instead of the registry. A server name
    /// from ansible.cfg `[galaxy] server_list` (`galaxy` is the default
    /// server), or a URL. Add --registry to publish to both.
    #[arg(short, long, value_name = "NAME|URL")]
    pub server: Option<String>,
    /// With --server: upload without waiting for the import result.
    #[arg(long, requires = "server")]
    pub no_wait: bool,
    /// With --server: seconds to wait for the import result.
    #[arg(long, value_name = "SECS", default_value_t = 600)]
    pub import_timeout: u64,
}

#[derive(Debug, Args)]
pub struct IndexArgs {
    /// Project directory (for apkg.toml and the EE name).
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    /// Tag of the index; platform images are read from `<tag>-<arch>`.
    #[arg(long)]
    pub tag: Option<String>,
    /// Platforms to join (repeatable or comma-separated); overrides
    /// `[ee] platforms`.
    #[arg(long = "platform", value_name = "OS/ARCH")]
    pub platforms: Vec<String>,
    #[command(flatten)]
    pub registry: RegistryArgs,
    /// Show what would be read and pushed without contacting the registry.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct InspectArgs {
    /// Local EE image reference or path to a collection .tar.gz.
    pub target: String,
    /// Pull the image if it is not present locally.
    #[arg(long)]
    pub pull: bool,
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// What to install: `ns.name[:VERSION|SPEC]` (collection in the
    /// configured registry), `ee:NAME[:TAG]`, or a full reference
    /// `host/repo[:tag|@digest]`. A SPEC is a range like `>=1.0,<2`.
    #[arg(value_name = "TARGET", required_unless_present_any = ["requirements", "editable"])]
    pub targets: Vec<String>,
    /// Install the collections listed in a requirements.yml (the
    /// ansible-galaxy format). Repeatable.
    #[arg(short = 'r', long = "requirements-file", value_name = "FILE")]
    pub requirements: Vec<PathBuf>,
    /// Install a local collection checkout (a directory with galaxy.yml)
    /// in editable mode: linked, not copied. `DIR[test]` also installs the
    /// `test` extra (test-requirements.txt). Repeatable.
    #[arg(short = 'e', long = "editable", value_name = "DIR")]
    pub editable: Vec<String>,
    /// Unpack collections into DIR/ansible_collections/<ns>/<name>.
    #[arg(short = 'p', long = "collections-path", value_name = "DIR")]
    pub collections_path: Option<PathBuf>,
    /// Write a PEP 427 wheel per collection into DIR, for pip or uv.
    #[arg(long, value_name = "DIR")]
    pub wheel_dir: Option<PathBuf>,
    /// Install collections and their Python requirements into this
    /// virtualenv (created if missing). Without -p, --wheel-dir or --venv:
    /// $VIRTUAL_ENV, else ./.venv (created for a local checkout).
    #[arg(long, value_name = "DIR")]
    pub venv: Option<PathBuf>,
    /// Python for a new virtualenv: a version (3.12; uv downloads it if
    /// needed) or an interpreter. An existing venv must match the version.
    #[arg(long, value_name = "VERSION|PATH")]
    pub python: Option<String>,
    /// ansible-core to install: a version (2.19.4), a minor release (2.19,
    /// newest patch), a range ('>=2.17'), a branch or tag (devel,
    /// stable-2.18), a URL, or none. Default: newest allowed by the
    /// collections.
    #[arg(long, value_name = "SPEC")]
    pub ansible_core: Option<String>,
    /// Also install this Python package, in the same resolution.
    /// Repeatable.
    #[arg(long = "with", value_name = "REQUIREMENT")]
    pub with: Vec<String>,
    /// Also install ansible-dev-tools (same as --with ansible-dev-tools).
    #[arg(long)]
    pub seed: bool,
    /// Give a new virtualenv access to the system site-packages.
    #[arg(long)]
    pub system_site_packages: bool,
    /// Tool that installs into the virtualenv.
    #[arg(long, value_enum, default_value_t)]
    pub installer: crate::install::venv::InstallerChoice,
    /// Do not check the system packages (bindep) collections declare.
    #[arg(long)]
    pub no_system_check: bool,
    /// Collections outside the venv / -p directory that ansible-core would
    /// use instead: warn after installing, cfg (point ./ansible.cfg at this
    /// workspace), restrictive (refuse while any exist), or none.
    #[arg(
        long,
        visible_alias = "isolation-mode",
        alias = "im",
        value_enum,
        default_value_t,
        env = "APKG_ISOLATION",
        value_name = "MODE"
    )]
    pub isolation: crate::isolation::Mode,
    /// Look collections up only in this source: a Galaxy server URL, or the
    /// name of an ansible.cfg server or [[source]] entry.
    #[arg(short = 's', long, value_name = "NAME|URL")]
    pub server: Option<String>,
    /// Install only the named collections, not their collection
    /// dependencies.
    #[arg(long)]
    pub no_deps: bool,
    /// Reinstall even if the same version is already present.
    #[arg(long)]
    pub force: bool,
    /// Resolve versions and show what would be installed.
    #[arg(long)]
    pub dry_run: bool,
    /// Project directory (for apkg.toml).
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    #[command(flatten)]
    pub registry: RegistryArgs,
}

#[derive(Debug, Args)]
pub struct SelfUpdateArgs {
    /// Only report whether another version is available; change nothing.
    #[arg(long)]
    pub check: bool,
    /// Install this version (e.g. 0.6.0) instead of the latest; may be a
    /// downgrade.
    #[arg(long, value_name = "VERSION")]
    pub version: Option<semver::Version>,
    /// Reinstall even if already at that version.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Project directory (for apkg.toml).
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    #[command(flatten)]
    pub registry: RegistryArgs,
    /// Toolchain image to check for.
    #[arg(long)]
    pub toolchain_image: Option<String>,
    /// EE platforms to check emulation for; overrides `[ee] platforms`.
    #[arg(long = "platform", value_name = "OS/ARCH")]
    pub platforms: Vec<String>,
}

/// Configure logging: warnings by default; `RUST_LOG` overrides `-v`.
pub fn init_tracing(verbose: u8) {
    let level = match verbose {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(format!("apkg={level}")));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(crate::ui::LogWriter)
        .with_target(false)
        .without_time()
        .try_init();
}

/// Print a failed run's error, with where the full tool output was saved.
pub fn report_error(e: &anyhow::Error) {
    use console::style;
    eprintln!("{} {e:#}", style("error:").for_stderr().red().bold());
    if let Some(log) = crate::ui::save_log() {
        eprintln!(
            "  {} {}  {}",
            style("full output:").for_stderr().dim(),
            log.display(),
            style("(or rerun with -v to stream it)").for_stderr().dim()
        );
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting async runtime")
}

mod dispatch;
pub use dispatch::run;
pub(crate) use dispatch::{check, install};

#[cfg(test)]
mod tests;
