//! `apkg tree`: installed collections and their collection dependencies.

use std::collections::HashSet;
use std::fmt;

use anyhow::{Result, bail};
use console::style;
use serde::Serialize;

use crate::inventory::{Inventory, pep440};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    pub fqcn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The range the parent asked for (absent at the top).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wanted: Option<String>,
    /// Not installed at all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// Installed, but outside `wanted`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mismatch: bool,
    /// Already shown above; its dependencies are not repeated.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TreeReport {
    pub location: String,
    pub roots: Vec<Node>,
}

/// The tree under `roots`, or under every collection nothing else depends
/// on when `roots` is empty.
pub fn report(inv: &Inventory, roots: &[String]) -> Result<TreeReport> {
    let tops: Vec<String> = if roots.is_empty() {
        let mut tops: Vec<String> = inv
            .collections
            .iter()
            .filter(|c| inv.dependents(&c.fqcn).is_empty())
            .map(|c| c.fqcn.clone())
            .collect();
        // A dependency cycle leaves no top: show everything then.
        if tops.is_empty() {
            tops = inv.collections.iter().map(|c| c.fqcn.clone()).collect();
        }
        tops
    } else {
        for r in roots {
            if inv.get(r).is_none() {
                bail!("{r} is not installed in {}", inv.location.path().display());
            }
        }
        roots.to_vec()
    };
    let mut seen = HashSet::new();
    let roots = tops
        .iter()
        .map(|t| node(inv, t, None, &mut seen, &mut Vec::new()))
        .collect();
    Ok(TreeReport {
        location: inv.location.path().display().to_string(),
        roots,
    })
}

fn node(
    inv: &Inventory,
    fqcn: &str,
    wanted: Option<&str>,
    seen: &mut HashSet<String>,
    stack: &mut Vec<String>,
) -> Node {
    let mut n = Node {
        fqcn: fqcn.to_owned(),
        version: None,
        wanted: wanted.map(str::to_owned),
        missing: false,
        mismatch: false,
        repeated: false,
        dependencies: Vec::new(),
    };
    let Some(c) = inv.get(fqcn) else {
        n.missing = true;
        return n;
    };
    n.version = c.version.clone();
    if let (Some(w), Some(v)) = (wanted, c.version.as_deref()) {
        n.mismatch = pep440::collection_satisfies(w, v) == Some(false);
    }
    if stack.iter().any(|s| s == fqcn) || !seen.insert(fqcn.to_owned()) {
        n.repeated = !c.dependencies.is_empty();
        return n;
    }
    stack.push(fqcn.to_owned());
    for (dep, spec) in &c.dependencies {
        n.dependencies.push(node(inv, dep, Some(spec), seen, stack));
    }
    stack.pop();
    n
}

impl fmt::Display for TreeReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", style(&self.location).for_stdout().bold())?;
        if self.roots.is_empty() {
            writeln!(f, "  (no collections)")?;
        }
        for r in &self.roots {
            write_node(f, r, "", None)?;
        }
        Ok(())
    }
}

/// `last`: `None` for a top-level node, else whether it is the last child.
fn write_node(
    f: &mut fmt::Formatter<'_>,
    n: &Node,
    prefix: &str,
    last: Option<bool>,
) -> fmt::Result {
    let branch = match last {
        None => "",
        Some(true) => "└── ",
        Some(false) => "├── ",
    };
    let mut line = format!("{prefix}{branch}{}", style(&n.fqcn).for_stdout().bold());
    if let Some(v) = &n.version {
        line.push_str(&format!(" {v}"));
    }
    if let Some(w) = n
        .wanted
        .as_deref()
        .filter(|w| !w.trim().is_empty() && w.trim() != "*")
    {
        line.push_str(&format!(" {}", style(format!("({w})")).for_stdout().dim()));
    }
    if n.missing {
        line.push_str(&format!(" {}", style("missing").for_stdout().red().bold()));
    } else if n.mismatch {
        line.push_str(&format!(
            " {}",
            style("out of range").for_stdout().red().bold()
        ));
    }
    if n.repeated {
        line.push_str(&format!(" {}", style("(see above)").for_stdout().dim()));
    }
    writeln!(f, "{line}")?;
    let child_prefix = match last {
        None => prefix.to_owned(),
        Some(true) => format!("{prefix}    "),
        Some(false) => format!("{prefix}│   "),
    };
    for (i, d) in n.dependencies.iter().enumerate() {
        write_node(f, d, &child_prefix, Some(i + 1 == n.dependencies.len()))?;
    }
    Ok(())
}
