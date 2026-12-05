//! Collection version requests, tag selection, and SemVer → PEP 440.

use std::fmt;

use anyhow::{Context, Result, bail};
use semver::{Version, VersionReq};

/// The version a user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionSpec {
    /// Highest non-prerelease tag.
    Latest,
    /// Exactly this version (`ns.name:1.2.0`, `ns.name==1.2.0`).
    Exact(Version),
    /// A range (`ns.name:>=1.2.0,<2.0.0`, `*`).
    Range(VersionReq),
}

impl VersionSpec {
    /// Parse the part after `:` or `==`. A bare version is exact, as in
    /// `requirements.yml` (the semver crate would read it as `^1.2.0`).
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        if raw.is_empty() || raw == "latest" {
            return Ok(Self::Latest);
        }
        let bare = raw.strip_prefix("==").map_or(raw, str::trim);
        if let Ok(v) = Version::parse(bare) {
            return Ok(Self::Exact(v));
        }
        if raw.contains("!=") {
            bail!("version range '{raw}': '!=' is not supported yet");
        }
        let req = VersionReq::parse(raw)
            .with_context(|| format!("'{raw}' is not a version or version range"))?;
        Ok(Self::Range(req))
    }

    pub fn matches(&self, v: &Version) -> bool {
        match self {
            Self::Latest => v.pre.is_empty(),
            Self::Exact(want) => v == want,
            Self::Range(req) => req.matches(v),
        }
    }
}

impl fmt::Display for VersionSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Latest => f.write_str("latest"),
            Self::Exact(v) => write!(f, "{v}"),
            Self::Range(r) => write!(f, "{r}"),
        }
    }
}

/// Version encoded in an OCI tag. apkg tags collections with the version,
/// `+` replaced by `_` (OCI tags cannot contain `+`).
pub fn tag_version(tag: &str) -> Option<Version> {
    Version::parse(&tag.replace('_', "+")).ok()
}

/// The tag holding the highest version that satisfies `spec`.
pub fn select_tag(tags: &[String], spec: &VersionSpec) -> Option<(String, Version)> {
    tags.iter()
        .filter_map(|t| tag_version(t).map(|v| (t.clone(), v)))
        .filter(|(_, v)| spec.matches(v))
        .max_by(|a, b| a.1.cmp(&b.1))
}

/// Convert a collection's SemVer version to a PEP 440 version for wheel
/// metadata.
///
/// `1.2.0` → `1.2.0`; `1.0.0-beta.2` → `1.0.0b2`; `2.0.0-rc1` → `2.0.0rc1`;
/// `1.0.0-dev.3` → `1.0.0.dev3`; build metadata becomes a local version:
/// `1.0.0+abc.1` → `1.0.0+abc.1`. Prerelease labels with no PEP 440
/// equivalent are an error rather than a silently different ordering.
pub fn to_pep440(v: &Version) -> Result<String> {
    let mut out = format!("{}.{}.{}", v.major, v.minor, v.patch);
    if !v.pre.is_empty() {
        out.push_str(&pre_release(v.pre.as_str()).with_context(|| {
            format!(
                "version {v}: prerelease '{}' has no Python equivalent",
                v.pre
            )
        })?);
    }
    if !v.build.is_empty() {
        let local: String = v
            .build
            .as_str()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '.' })
            .collect();
        out.push('+');
        out.push_str(&local.to_lowercase());
    }
    Ok(out)
}

fn pre_release(pre: &str) -> Option<String> {
    let lower = pre.to_lowercase();
    // Split the label from its number: "beta.2", "beta2", "rc-1", "alpha".
    let label: String = lower
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let rest = lower[label.len()..].trim_start_matches(['.', '-', '_']);
    let num = if rest.is_empty() {
        0
    } else {
        rest.parse::<u64>().ok()?
    };
    let pep = match label.as_str() {
        "a" | "alpha" => "a",
        "b" | "beta" => "b",
        "c" | "rc" | "pre" | "preview" => "rc",
        "dev" => return Some(format!(".dev{num}")),
        _ => return None,
    };
    Some(format!("{pep}{num}"))
}
