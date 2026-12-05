//! `ade`: ansible-dev-environment's command line, run by apkg.
//!
//! Started as `ade` (a link or copy of the binary named `ade`) or as
//! `apkg ade ...`, apkg accepts ade's options, translates them to the
//! matching `apkg` command line ([`translate`]) and runs that, so callers
//! written for ade (tox-ansible, the VS Code extension) work unchanged:
//!
//! * `ade --version` prints [`ADE_VERSION`], the ade release whose command
//!   line this matches, alone on the line as ade does (callers compare it).
//! * Exit codes are ade's: 0 success, 1 error, 2 success with warnings.
//! * ade's defaults: ansible-dev-tools installed (`--seed`), isolation
//!   `cfg`, venv `$VIRTUAL_ENV` else `.venv`.
//! * After an install, `Note: All required system packages are installed.`
//!   when the bindep check found nothing missing (the VS Code extension
//!   looks for it).
//!
//! See docs/src/content/docs/ade/command-line.md.

pub mod args;
mod inspect;
mod log;
mod translate;

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;

use args::{AdeCli, AdeCommand, Common};
pub use inspect::inspect;
pub use translate::translate;

/// The ade release whose command line `ade` matches; `ade --version`.
pub const ADE_VERSION: &str = "26.11.0";

/// Exit code for success with warnings, as ade.
const WARNINGS: u8 = 2;

/// True when the binary was started under the name `ade`.
pub fn invoked_as_ade(argv0: &std::ffi::OsStr) -> bool {
    Path::new(argv0)
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("ade"))
}

/// Run ade's command line. `args[0]` is the program name.
pub fn main(args: Vec<OsString>) -> ExitCode {
    let cli = match AdeCli::try_parse_from(args) {
        Ok(c) => c,
        // Help, and usage errors (exit 2, as argparse).
        Err(e) => e.exit(),
    };
    if cli.version {
        println!("{ADE_VERSION}");
        return ExitCode::SUCCESS;
    }
    let Some(command) = cli.command else {
        eprintln!("error: a command is required: install, uninstall, list, check, tree or inspect");
        return ExitCode::from(WARNINGS);
    };
    let env = Env::from_process();
    let res = Resolved::new(&cli.common, &env);
    if !res.ansi {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }
    crate::ui::init(crate::ui::Mode::detect(res.verbose));
    crate::cli::init_tracing(res.verbose);
    let mut log = log::LogFile::open(&cli.common);
    match run(&command, &res, &env) {
        Ok(out) => {
            print!("{}", out.text);
            log.write(&out.text);
            if out.failed {
                ExitCode::FAILURE
            } else if out.warnings {
                ExitCode::from(WARNINGS)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            crate::cli::report_error(&e);
            log.write(&format!("Critical: {e:#}\n"));
            ExitCode::FAILURE
        }
    }
}

/// The environment variables ade reads.
#[derive(Debug, Default, Clone)]
pub struct Env {
    pub no_color: Option<String>,
    pub ade_uv: Option<String>,
    pub ade_seed: Option<String>,
    pub ade_verbose: Option<String>,
    pub virtual_env: Option<String>,
}

impl Env {
    fn from_process() -> Self {
        let get = |k: &str| std::env::var(k).ok();
        Self {
            no_color: get("NO_COLOR"),
            // SKIP_UV is ade's deprecated spelling of ADE_UV.
            ade_uv: get("ADE_UV").or_else(|| get("SKIP_UV")),
            ade_seed: get("ADE_SEED"),
            ade_verbose: get("ADE_VERBOSE"),
            virtual_env: get("VIRTUAL_ENV"),
        }
    }
}

/// ade's boolean environment values (its `str_to_bool`).
pub(crate) fn env_bool(v: Option<&str>) -> Option<bool> {
    match v?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "t" | "yes" | "y" | "on" => Some(true),
        "0" | "false" | "f" | "no" | "n" | "off" => Some(false),
        _ => None,
    }
}

/// A flag pair, then its environment variable, then the default.
pub(crate) fn pair(on: bool, off: bool, env: Option<&str>, default: bool) -> bool {
    if off {
        false
    } else if on {
        true
    } else {
        env_bool(env).unwrap_or(default)
    }
}

/// Global options after flags and environment are combined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub ansi: bool,
    pub uv: bool,
    pub verbose: u8,
}

impl Resolved {
    pub fn new(c: &Common, env: &Env) -> Self {
        let no_color = env.no_color.as_deref().is_some_and(|v| !v.is_empty());
        let env_verbose = env
            .ade_verbose
            .as_deref()
            .and_then(|v| v.trim().parse().ok());
        Self {
            ansi: pair(c.ansi, c.no_ansi, None, !no_color),
            uv: pair(c.uv, c.no_uv, env.ade_uv.as_deref(), true),
            verbose: if c.verbose > 0 {
                c.verbose
            } else {
                env_verbose.unwrap_or(0)
            },
        }
    }
}

struct Outcome {
    text: String,
    warnings: bool,
    failed: bool,
}

fn run(command: &AdeCommand, res: &Resolved, env: &Env) -> Result<Outcome> {
    if let AdeCommand::Inspect(l1) = command {
        let json = serde_json::to_string_pretty(&inspect(&translate::venv(l1, env))?)?;
        return Ok(Outcome {
            text: format!("{json}\n"),
            warnings: false,
            failed: false,
        });
    }
    let argv = translate(command, res, env, &std::env::current_dir()?)?;
    if res.verbose > 0 {
        eprintln!("apkg {}", argv[1..].join(" "));
    }
    let cli = crate::cli::Cli::try_parse_from(&argv)
        .map_err(|e| anyhow::anyhow!("{}", e.render().to_string().trim()))
        .context("translating ade's options to apkg")?;
    use crate::cli::Command;
    match cli.command {
        Command::Install(a) => {
            let report = crate::cli::install(&a)?;
            let mut text = report.to_string();
            if report.system_ok() {
                text.push_str("Note: All required system packages are installed.\n");
            }
            Ok(Outcome {
                text,
                warnings: report.has_warnings(),
                failed: false,
            })
        }
        Command::Check(a) => {
            let report = crate::cli::check(&a)?;
            Ok(Outcome {
                text: report.to_string(),
                warnings: !report.warnings.is_empty(),
                failed: report.failed(),
            })
        }
        other => {
            // list, tree, uninstall print themselves.
            let code = crate::cli::run(crate::cli::Cli {
                verbose: cli.verbose,
                json: false,
                command: other,
            })?;
            Ok(Outcome {
                text: String::new(),
                warnings: false,
                failed: code != ExitCode::SUCCESS,
            })
        }
    }
}

#[cfg(test)]
mod tests;
