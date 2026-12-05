//! ade's command line (ansible-dev-environment 26.x), as clap.
//!
//! Every option ade accepts parses, including the ones apkg has no use for
//! (log file level, `--cpi`), so callers written for ade never fail on an
//! unknown option. Boolean pairs (`--seed/--no-seed`, `--uv/--no-uv`,
//! `--ansi/--no-ansi`) are two flags resolved with their environment
//! variable in [`Resolved`](super::Resolved).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "ade",
    about = "A pip-like ansible collection installer (ansible-dev-environment command line, run by apkg).",
    disable_version_flag = true
)]
pub struct AdeCli {
    /// Show the ade version this command line matches, and exit.
    #[arg(short = 'V', long = "version")]
    pub version: bool,
    #[command(flatten)]
    pub common: Common,
    #[command(subcommand)]
    pub command: Option<AdeCommand>,
}

/// Options ade accepts before and after the subcommand.
#[derive(Debug, Args, Default, Clone)]
pub struct Common {
    /// Use ANSI colour codes (default; NO_COLOR turns them off).
    #[arg(long, global = true, overrides_with = "no_ansi")]
    pub ansi: bool,
    #[arg(long, global = true, overrides_with = "ansi")]
    pub no_ansi: bool,
    /// Also write the output to this file.
    #[arg(
        long = "lf",
        visible_alias = "log-file",
        global = true,
        value_name = "FILE"
    )]
    pub log_file: Option<PathBuf>,
    /// Accepted for compatibility; apkg logs with -v.
    #[arg(
        long = "ll",
        visible_alias = "log-level",
        global = true,
        value_name = "LEVEL"
    )]
    pub log_level: Option<LogLevel>,
    /// Append to the log file (true, default) or replace it (false).
    #[arg(
        long = "la",
        visible_alias = "log-append",
        global = true,
        value_name = "BOOL"
    )]
    pub log_append: Option<TrueFalse>,
    /// Use uv if found (default; ADE_UV).
    #[arg(long, global = true, overrides_with = "no_uv")]
    pub uv: bool,
    /// Use pip, not uv.
    #[arg(long, global = true, overrides_with = "uv")]
    pub no_uv: bool,
    /// More output; repeatable (ADE_VERBOSE).
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LogLevel {
    Notset,
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TrueFalse {
    True,
    False,
}

#[derive(Debug, Subcommand)]
pub enum AdeCommand {
    /// Check installed collections.
    Check(Level1),
    /// Inspect installed collections (JSON).
    Inspect(Level1),
    /// List installed collections.
    List(Level1),
    /// Generate a dependency tree.
    Tree(Level1),
    /// Install a collection.
    Install(InstallOpts),
    /// Uninstall a collection.
    Uninstall(Level2),
}

/// Options shared by every subcommand.
#[derive(Debug, Args, Clone)]
pub struct Level1 {
    /// Target virtual environment ($VIRTUAL_ENV, else .venv). Created by
    /// install if missing.
    #[arg(long, value_name = "DIRECTORY")]
    pub venv: Option<PathBuf>,
    /// Accepted for compatibility; with -r the file is installed as usual.
    #[arg(long = "cpi", visible_alias = "collection-pre-install")]
    pub cpi: bool,
    /// Give a new virtual environment access to the system site-packages.
    #[arg(long = "ssp", visible_alias = "system-site-packages")]
    pub system_site_packages: bool,
}

/// Options of install and uninstall.
#[derive(Debug, Args, Clone)]
pub struct Level2 {
    #[command(flatten)]
    pub level1: Level1,
    /// Collection name (ns.name, with an optional specifier like
    /// `>=1.0`) or path to a collection, with extras (`.[test]`).
    #[arg(value_name = "COLLECTION_SPECIFIER")]
    pub specifiers: Vec<String>,
    /// Install from (or uninstall what is in) this requirements file.
    #[arg(short = 'r', long = "requirement", value_name = "FILE")]
    pub requirement: Option<PathBuf>,
}

#[derive(Debug, Args, Clone)]
pub struct InstallOpts {
    #[command(flatten)]
    pub level2: Level2,
    /// ansible-core version, branch or URL (2.19.0, stable-2.16, devel).
    #[arg(
        long = "acv",
        visible_alias = "ansible-core-version",
        env = "ADE_ANSIBLE_CORE_VERSION",
        value_name = "VERSION"
    )]
    pub ansible_core_version: Option<String>,
    /// Install editable.
    #[arg(short = 'e', long)]
    pub editable: bool,
    /// Python for the virtual environment: a version, name or path.
    #[arg(short = 'p', long, env = "ADE_PYTHON", value_name = "PYTHON")]
    pub python: Option<String>,
    /// Install ansible-dev-tools (default; ADE_SEED).
    #[arg(
        long,
        overrides_with = "no_seed",
        alias = "adt",
        alias = "ansible-dev-tools"
    )]
    pub seed: bool,
    /// Do not install ansible-dev-tools.
    #[arg(long, overrides_with = "seed")]
    pub no_seed: bool,
    /// ansible-dev-tools version (e.g. 25.4.0).
    #[arg(
        long = "adtv",
        visible_alias = "ansible-dev-tools-version",
        env = "ADE_ANSIBLE_DEV_TOOLS_VERSION",
        value_name = "VERSION"
    )]
    pub ansible_dev_tools_version: Option<String>,
    /// Isolation mode: restrictive, cfg (default) or none.
    #[arg(
        long = "im",
        visible_alias = "isolation-mode",
        env = "ADE_ISOLATION_MODE",
        default_value = "cfg",
        value_name = "MODE"
    )]
    pub isolation_mode: IsolationMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum IsolationMode {
    Restrictive,
    Cfg,
    None,
}
