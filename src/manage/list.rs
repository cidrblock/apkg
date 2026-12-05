//! `apkg list`: the collections in a virtualenv or `-p` directory.

use std::fmt;

use console::style;
use serde::Serialize;

use crate::inventory::{Installed, Inventory, Kind};
use crate::isolation::Shadow;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListReport {
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansible_core: Option<String>,
    pub collections: Vec<Installed>,
    /// Copies elsewhere on ansible-core's path that it uses instead.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadows: Vec<Shadow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub fn report(inv: &Inventory, shadows: Vec<Shadow>) -> ListReport {
    ListReport {
        location: inv.location.path().display().to_string(),
        ansible_core: inv.ansible_core.clone(),
        collections: inv.collections.clone(),
        shadows,
        warnings: inv.warnings.clone(),
    }
}

impl fmt::Display for ListReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.collections.len();
        let core = self
            .ansible_core
            .as_deref()
            .map(|v| format!(", ansible-core {v}"))
            .unwrap_or_default();
        writeln!(
            f,
            "{} ({n} collection{}{core})",
            style(&self.location).for_stdout().bold(),
            if n == 1 { "" } else { "s" }
        )?;
        let width = self
            .collections
            .iter()
            .map(|c| c.fqcn.len())
            .max()
            .unwrap_or(0);
        let vwidth = self
            .collections
            .iter()
            .map(|c| c.version.as_deref().unwrap_or("?").len())
            .max()
            .unwrap_or(0);
        for c in &self.collections {
            let version = c.version.as_deref().unwrap_or("?");
            let mut notes = Vec::new();
            match c.kind {
                Kind::Wheel | Kind::Directory => {}
                Kind::Editable | Kind::Link => {
                    notes.push(format!("{} {}", c.kind.label(), c.path.display()))
                }
                Kind::Unmanaged => notes.push("unmanaged".to_owned()),
            }
            if let Some(s) = self.shadows.iter().find(|s| s.fqcn == c.fqcn) {
                notes.push(
                    style(format!(
                        "shadowed by {} {}",
                        s.path.display(),
                        s.version.as_deref().unwrap_or("")
                    ))
                    .for_stdout()
                    .yellow()
                    .to_string(),
                );
            }
            let line = format!(
                "  {:width$}  {:vwidth$}  {}",
                c.fqcn,
                version,
                style(notes.join(", ")).for_stdout().dim()
            );
            writeln!(f, "{}", line.trim_end())?;
        }
        for w in &self.warnings {
            writeln!(f, "{} {w}", style("!").for_stdout().yellow().bold())?;
        }
        Ok(())
    }
}
