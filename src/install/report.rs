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
    /// Collection dependencies from MANIFEST.json (not installed by this
    /// version of apkg).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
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
        let deps: BTreeMap<&String, &String> = self
            .items
            .iter()
            .flat_map(|i| i.dependencies.iter())
            .collect();
        let missing: Vec<String> = deps
            .into_iter()
            .filter(|(fqcn, _)| !self.items.iter().any(|i| &i.name == *fqcn))
            .map(|(fqcn, req)| format!("{fqcn} {req}"))
            .collect();
        if !missing.is_empty() {
            let mark = style("!").for_stdout().yellow().bold();
            writeln!(
                f,
                "{mark} collection dependencies are not installed automatically yet; \
                 also install: {}",
                missing.join(", ")
            )?;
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
