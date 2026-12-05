//! Result of `apkg install`, for humans or as JSON.

use std::collections::BTreeMap;
use std::fmt;

use console::style;
use serde::Serialize;

/// Everything one `apkg install` did.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct InstallReport {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    pub items: Vec<Item>,
    /// Virtualenv the collections went into (`--venv`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub venv: Option<String>,
    /// `uv` or `pip`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installer: Option<String>,
    /// Command that would run (dry run with `--venv`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// ansible-core version in the virtualenv afterwards.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansible_core: Option<String>,
    /// System packages (bindep) the collections declare.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<super::system::SystemCheck>,
    /// Collection dependencies skipped with `--no-deps`, `fqcn → range`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub not_followed: BTreeMap<String, String>,
    /// Anything ignored that is not about one collection (roles in a
    /// requirements file, ...).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Whether ansible-core will use what was installed (`--isolation`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isolation: Option<crate::isolation::IsolationReport>,
}

impl InstallReport {
    /// Anything to warn about: ade's exit code 2.
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
            || self.items.iter().any(|i| !i.warnings.is_empty())
            || self.system.as_ref().is_some_and(|s| !s.missing.is_empty())
            || self
                .isolation
                .as_ref()
                .is_some_and(|i| !i.shadows.is_empty() || !i.warnings.is_empty())
    }

    /// No system package the collections declare is missing (true when
    /// none declare any; false when the check did not run).
    pub fn system_ok(&self) -> bool {
        !self.dry_run
            && self
                .system
                .as_ref()
                .is_none_or(|s| s.missing.is_empty() && s.skipped.is_none())
    }
}

/// One installed (or planned) collection or EE.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Item {
    /// `collection` or `ee`.
    pub kind: String,
    /// `namespace.name` for collections, the image for EEs.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub reference: String,
    /// Manifest digest (collections).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Local image ID (EEs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
    /// `installed`, `replaced <old>`, `already installed`, `wheel written`,
    /// `pulled`, `would install`, `would pull`.
    pub action: String,
    /// Unpacked collection directory (`-p`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Wheel file (`--wheel-dir`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wheel: Option<String>,
    /// `Requires-Dist` of the wheel.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// File the Python requirements came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_source: Option<String>,
    /// Collection dependencies from MANIFEST.json.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    /// Collections that depend on this one (`ns.name version`); empty when
    /// it was only requested on the command line.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required_by: Vec<String>,
    /// Command that would run (dry run of an EE).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl Item {
    pub fn collection(reference: &str, digest: &str) -> Self {
        Self {
            kind: "collection".into(),
            name: reference.into(),
            reference: reference.into(),
            digest: Some(digest.into()),
            ..Self::default()
        }
    }

    pub fn ee(image: &str) -> Self {
        Self {
            kind: "ee".into(),
            name: image.into(),
            reference: image.into(),
            ..Self::default()
        }
    }
}

impl fmt::Display for InstallReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for item in &self.items {
            write!(f, "{item}")?;
        }
        if let Some(venv) = &self.venv {
            let installer = self.installer.as_deref().unwrap_or("pip");
            let verb = if self.dry_run { "would go" } else { "went" };
            let n = self.items.iter().filter(|i| i.kind == "collection").count();
            let mark = if self.dry_run {
                style("•").for_stdout().cyan()
            } else {
                style("✔").for_stdout().green().bold()
            };
            let what = if n == 1 {
                "1 collection".to_owned()
            } else {
                format!("{n} collections")
            };
            let core = self
                .ansible_core
                .as_ref()
                .map(|v| format!(", ansible-core {v}"))
                .unwrap_or_default();
            writeln!(
                f,
                "{mark} {what} {verb} into virtualenv {} ({installer}{core})",
                style(venv).for_stdout().bold()
            )?;
            if let Some(c) = &self.command {
                writeln!(f, "  {}", style(format!("$ {c}")).for_stdout().dim())?;
            }
        }
        if let Some(sys) = &self.system {
            let mark = style("!").for_stdout().yellow().bold();
            let by = sys.declared_by.join(", ");
            if !sys.missing.is_empty() {
                writeln!(
                    f,
                    "{mark} system packages missing: {} (declared by {by}); \
                     install them with your OS package manager",
                    sys.missing.join(", ")
                )?;
            } else if let Some(why) = &sys.skipped {
                writeln!(
                    f,
                    "{mark} system packages declared by {by} not checked ({why})"
                )?;
            }
        }
        if !self.not_followed.is_empty() {
            let mark = style("!").for_stdout().yellow().bold();
            let list: Vec<String> = self
                .not_followed
                .iter()
                .map(|(fqcn, req)| format!("{fqcn} {req}"))
                .collect();
            writeln!(
                f,
                "{mark} --no-deps: these dependencies were not installed: {}",
                list.join(", ")
            )?;
        }
        for w in &self.warnings {
            writeln!(f, "{} {w}", style("!").for_stdout().yellow().bold())?;
        }
        if let Some(iso) = &self.isolation {
            if let Some(a) = &iso.ansible_cfg {
                let mark = if a.dry_run {
                    style("•").for_stdout().cyan()
                } else {
                    style("✔").for_stdout().green().bold()
                };
                writeln!(f, "{mark} {a}")?;
            }
            for w in iso
                .lines()
                .iter()
                .skip(usize::from(iso.ansible_cfg.is_some()))
            {
                writeln!(f, "{} {w}", style("!").for_stdout().yellow().bold())?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let planned = self.action.starts_with("would");
        let mark = if planned {
            style("•").for_stdout().cyan()
        } else {
            style("✔").for_stdout().green().bold()
        };
        let what = match &self.version {
            Some(v) => format!("{} {v}", self.name),
            None => self.name.clone(),
        };
        writeln!(
            f,
            "{mark} {} {}: {}",
            self.kind,
            self.action,
            style(what).for_stdout().bold()
        )?;
        let dim = |s: String| style(s).for_stdout().dim().to_string();
        if self.reference != self.name {
            writeln!(f, "  {}", dim(format!("from {}", self.reference)))?;
        }
        if let Some(p) = &self.path {
            writeln!(f, "  {}", dim(format!("path   {p}")))?;
        }
        if !self.required_by.is_empty() {
            writeln!(
                f,
                "  {}",
                dim(format!("for    {}", self.required_by.join(", ")))
            )?;
        }
        if let Some(w) = &self.wheel {
            writeln!(f, "  {}", dim(format!("wheel  {w}")))?;
        }
        if !self.requires.is_empty() {
            writeln!(
                f,
                "  {}",
                dim(format!("needs  {}", self.requires.join(", ")))
            )?;
        }
        if let Some(c) = &self.command {
            writeln!(f, "  {}", dim(format!("$ {c}")))?;
        }
        for w in &self.warnings {
            writeln!(f, "  {} {w}", style("!").for_stdout().yellow())?;
        }
        Ok(())
    }
}
