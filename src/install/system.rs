//! System packages collections declare (bindep), checked after install.
//!
//! Each collection's `bindep.txt`, or `dependencies.system` in
//! `meta/execution-environment.yml` (a file in the collection or an inline
//! list), is merged into one bindep file and checked with
//! `uv tool run bindep -b`. Missing packages are a warning, never an error:
//! apkg cannot install them, and they may only matter for some modules.

use std::path::Path;

use serde::Serialize;

use super::archive::Archive;
use super::venv::Installer;
use crate::runner::CommandSpec;

/// The bindep lines of one collection, if it declares any.
pub fn declared(archive: &Archive) -> Option<Vec<String>> {
    let meta = [
        "meta/execution-environment.yml",
        "meta/execution-environment.yaml",
    ]
    .iter()
    .find_map(|p| archive.text(p))
    .and_then(|t| yaml_serde::from_str::<yaml_serde::Value>(&t).ok());
    let system = meta
        .as_ref()
        .and_then(|d| d.get("dependencies"))
        .and_then(|d| d.get("system"));
    let text = match system {
        Some(v) if v.is_sequence() => {
            let lines: Vec<String> = v
                .as_sequence()?
                .iter()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect();
            return (!lines.is_empty()).then_some(lines);
        }
        Some(v) => archive.text(&super::archive::clean_path(v.as_str()?).ok()?)?,
        None => archive.text("bindep.txt")?,
    };
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    (!lines.is_empty()).then_some(lines)
}

/// Outcome of the system package check.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SystemCheck {
    /// Collections that declare system packages.
    pub declared_by: Vec<String>,
    /// Packages bindep reports missing on this host.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// Why the check did not run, if it did not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// The command that checks `file`.
pub fn bindep_command(uv: &Path, file: &Path) -> CommandSpec {
    CommandSpec::new(uv.display().to_string())
        .args(["tool", "run", "--quiet", "bindep", "-b", "-f"])
        .arg(file.display().to_string())
}

/// Parse `bindep -b` output: one missing package per line.
pub fn parse_missing(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(' '))
        .map(str::to_owned)
        .collect()
}

/// Check `lines` (merged from `declared_by`) on this host.
pub fn check(installer: &Installer, declared_by: Vec<String>, lines: &[String]) -> SystemCheck {
    let mut out = SystemCheck {
        declared_by,
        ..SystemCheck::default()
    };
    let Installer::Uv(uv) = installer else {
        out.skipped = Some("needs uv to run bindep".into());
        return out;
    };
    let file = match tempfile::NamedTempFile::new() {
        Ok(f) => f,
        Err(e) => {
            out.skipped = Some(format!("cannot write a temporary file: {e}"));
            return out;
        }
    };
    if let Err(e) = std::fs::write(file.path(), lines.join("\n") + "\n") {
        out.skipped = Some(format!("cannot write a temporary file: {e}"));
        return out;
    }
    let step = crate::ui::step("Checking system packages (bindep)");
    match bindep_command(uv, file.path()).probe() {
        // 0: all present; 1: some missing, listed on stdout.
        Some((true, _)) => step.done_with("all present"),
        Some((false, text)) => {
            let missing = parse_missing(&text);
            if missing.is_empty() {
                step.done_with("not checked");
                out.skipped = Some(format!(
                    "bindep failed: {}",
                    text.lines().last().unwrap_or("no output").trim()
                ));
            } else {
                step.done_with(&format!("{} missing", missing.len()));
                out.missing = missing;
            }
        }
        None => {
            step.done_with("not checked");
            out.skipped = Some("could not run uv tool run bindep".into());
        }
    }
    out
}
