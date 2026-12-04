//! Result of a `build` or `publish`, printed for humans or as JSON.

use std::fmt;

use serde::Serialize;

use crate::oci::Pushed;

/// One manifest apkg pushed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Published {
    /// `image`, `artifact`, or `catalog`.
    pub role: String,
    pub reference: String,
    pub digest: String,
}

impl Published {
    pub fn new(role: &str, reference: impl Into<String>, digest: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            reference: reference.into(),
            digest: digest.into(),
        }
    }

    pub fn from_pushed(role: &str, p: &Pushed) -> Self {
        Self::new(role, p.reference.clone(), p.digest.clone())
    }
}

/// Outcome of a pipeline run.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Report {
    /// `ee` or `collection`.
    pub kind: String,
    /// Target image or artifact reference.
    pub reference: String,
    /// Local output: tarball path or local image reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Manifest that would be pushed (dry run only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<serde_json::Value>,
    /// Commands that would run (dry run only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub published: Vec<Published>,
}

impl Report {
    pub fn new(kind: &str, reference: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            reference: reference.into(),
            ..Default::default()
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = if self.dry_run {
            "would publish"
        } else if self.published.is_empty() {
            "built"
        } else {
            "published"
        };
        writeln!(f, "{} {verb}: {}", self.kind, self.reference)?;
        if let Some(local) = &self.local {
            writeln!(f, "  local:    {local}")?;
        }
        if let Some(catalog) = &self.catalog {
            writeln!(f, "  catalog:  {catalog}")?;
        }
        for c in &self.commands {
            writeln!(f, "  run:      {c}")?;
        }
        for p in &self.published {
            writeln!(
                f,
                "  {:<9} {}@{}",
                format!("{}:", p.role),
                p.reference,
                p.digest
            )?;
        }
        if let Some(m) = &self.manifest {
            let text = serde_json::to_string_pretty(m).map_err(|_| fmt::Error)?;
            writeln!(f, "  manifest:")?;
            for line in text.lines() {
                writeln!(f, "    {line}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_json() {
        let mut r = Report::new("collection", "r/x:1");
        r.published
            .push(Published::new("artifact", "r/x:1", "sha256:ab"));
        let text = r.to_string();
        assert!(text.starts_with("collection published: r/x:1"), "{text}");
        assert!(text.contains("artifact: r/x:1@sha256:ab"), "{text}");
        let v = serde_json::to_value(&r).unwrap();
        assert!(v.get("dry_run").is_none());
        assert_eq!(v["published"][0]["digest"], "sha256:ab");

        let mut d = Report::new("ee", "r/e:1");
        d.dry_run = true;
        d.commands.push("podman push x".into());
        assert!(d.to_string().contains("would publish"));
        assert!(d.to_string().contains("run:      podman push x"));
    }
}
