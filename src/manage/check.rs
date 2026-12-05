//! `apkg check`: are the installed collections' requirements met?

use std::fmt;

use console::style;
use serde::Serialize;

use crate::install::venv::Installer;
use crate::inventory::{Inventory, pep440};
use crate::isolation::Shadow;
use crate::runner::CommandSpec;

/// One problem `check` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// The collection with the unmet requirement (absent for Python
    /// problems from `pip check`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CheckReport {
    pub location: String,
    pub checked: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansible_core: Option<String>,
    pub problems: Vec<Problem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl CheckReport {
    pub fn failed(&self) -> bool {
        !self.problems.is_empty()
    }
}

/// Collection-level checks: every dependency installed at a version in
/// range, and ansible-core inside each `requires_ansible`. A dependency
/// that `shadows` hides is checked at the version ansible-core will load.
pub fn collections(inv: &Inventory, shadows: &[Shadow]) -> CheckReport {
    let mut r = CheckReport {
        location: inv.location.path().display().to_string(),
        checked: inv.collections.len(),
        ansible_core: inv.ansible_core.clone(),
        warnings: inv.warnings.clone(),
        ..CheckReport::default()
    };
    let mut problem = |c: &str, message: String| {
        r.problems.push(Problem {
            collection: Some(c.to_owned()),
            message,
        })
    };
    let mut warnings = Vec::new();
    for c in &inv.collections {
        for (dep, spec) in &c.dependencies {
            let shown = if spec.trim().is_empty() {
                "*"
            } else {
                spec.trim()
            };
            let Some(d) = inv.get(dep) else {
                problem(
                    &c.fqcn,
                    format!("needs {dep} {shown}, which is not installed"),
                );
                continue;
            };
            let shadow = shadows.iter().find(|s| &s.fqcn == dep);
            let effective = match shadow {
                Some(s) => s.version.as_deref(),
                None => d.version.as_deref(),
            };
            let Some(v) = effective else {
                warnings.push(format!(
                    "{}: cannot tell whether {dep} meets {shown} (it has no version)",
                    c.fqcn
                ));
                continue;
            };
            match (pep440::collection_satisfies(spec, v), shadow) {
                (Some(true), _) => {}
                (Some(false), Some(s)) => problem(
                    &c.fqcn,
                    format!(
                        "needs {dep} {shown}, but ansible-core loads {v} from {}",
                        s.path.display()
                    ),
                ),
                (Some(false), None) => problem(
                    &c.fqcn,
                    format!("needs {dep} {shown}, but {v} is installed"),
                ),
                (None, _) => warnings.push(format!(
                    "{}: cannot compare {dep} {v} with '{shown}'",
                    c.fqcn
                )),
            }
        }
        let (Some(req), true) = (
            &c.requires_ansible,
            matches!(inv.location, crate::inventory::Location::Venv(_)),
        ) else {
            continue;
        };
        match inv.ansible_core.as_deref() {
            None => warnings.push(format!(
                "{} requires ansible-core {req}, which is not installed in this virtualenv",
                c.fqcn
            )),
            Some(core) => match pep440::satisfies(req, core) {
                Some(true) => {}
                Some(false) => problem(
                    &c.fqcn,
                    format!("requires ansible-core {req}, but {core} is installed"),
                ),
                None => warnings.push(format!(
                    "{}: cannot compare ansible-core {core} with requires_ansible '{req}'",
                    c.fqcn
                )),
            },
        }
    }
    r.warnings.extend(warnings);
    r
}

/// `uv pip check` / `pip check` for the virtualenv's Python packages.
pub fn python_command(installer: &Installer, python: &std::path::Path) -> CommandSpec {
    let py = python.display().to_string();
    match installer {
        Installer::Uv(uv) => CommandSpec::new(uv.display().to_string())
            .args(["pip", "check", "--python"])
            .arg(py),
        Installer::Pip => CommandSpec::new(py).args(["-m", "pip", "check"]),
    }
}

/// The problem lines of failed `pip check` output, without uv's summary
/// lines.
pub fn python_problems(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| {
            !(l.starts_with("Using Python")
                || l.starts_with("Checked ")
                || l.starts_with("Found ")
                || l.starts_with("Resolved ")
                || l.starts_with("No broken requirements"))
        })
        .map(|l| l.trim_start_matches("- ").to_owned())
        .collect()
}

impl fmt::Display for CheckReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for p in &self.problems {
            let who = p
                .collection
                .as_deref()
                .map(|c| format!("{c} "))
                .unwrap_or_default();
            writeln!(
                f,
                "{} {}{}",
                style("✘").for_stdout().red().bold(),
                style(who).for_stdout().bold(),
                p.message
            )?;
        }
        for w in &self.warnings {
            writeln!(f, "{} {w}", style("!").for_stdout().yellow().bold())?;
        }
        let n = self.checked;
        let s = if n == 1 { "" } else { "s" };
        if self.problems.is_empty() {
            writeln!(
                f,
                "{} {n} collection{s} in {}: requirements met",
                style("✔").for_stdout().green().bold(),
                self.location
            )
        } else {
            let p = self.problems.len();
            writeln!(
                f,
                "{} {n} collection{s} in {}: {p} problem{}",
                style("✘").for_stdout().red().bold(),
                self.location,
                if p == 1 { "" } else { "s" }
            )
        }
    }
}
