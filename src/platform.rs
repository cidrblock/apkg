//! Target platforms for multi-architecture EE builds (`os/arch[/variant]`).

use std::fmt;
use std::str::FromStr;

use anyhow::{Result, bail};
use serde::Serialize;

/// One OCI platform, normalized to Go's `GOOS`/`GOARCH` names as the image
/// spec requires (`x86_64` becomes `amd64`, `aarch64` becomes `arm64`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Platform {
    pub os: String,
    #[serde(rename = "architecture")]
    pub arch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

/// Go architecture name for common aliases.
fn normalize_arch(arch: &str) -> String {
    match arch {
        "x86_64" | "x86-64" => "amd64".into(),
        "aarch64" => "arm64".into(),
        "armhf" | "armv7" | "armv7l" => "arm".into(),
        other => other.to_owned(),
    }
}

impl Platform {
    pub fn new(os: &str, arch: &str, variant: Option<&str>) -> Self {
        let arch = normalize_arch(arch);
        let variant = variant.map(str::to_owned).or_else(|| {
            // `armv7` names its variant in the architecture.
            (arch == "arm").then(|| "v7".to_owned())
        });
        // arm64's only variant is v8; drop it so `linux/arm64/v8` and
        // `linux/arm64` are the same platform, as container runtimes treat them.
        let variant = variant.filter(|v| !(arch == "arm64" && v == "v8"));
        Self {
            os: os.to_owned(),
            arch,
            variant,
        }
    }

    /// The platform apkg itself runs on, i.e. what a native build produces.
    pub fn host() -> Self {
        Self::new("linux", std::env::consts::ARCH, None)
    }

    /// Suffix for per-platform tags and file names: `amd64`, `arm64`,
    /// `arm-v7`; the OS is included only when it is not Linux.
    pub fn suffix(&self) -> String {
        let mut parts = Vec::new();
        if self.os != "linux" {
            parts.push(self.os.as_str());
        }
        parts.push(self.arch.as_str());
        if let Some(v) = &self.variant {
            parts.push(v.as_str());
        }
        parts.join("-")
    }

    /// `platform` object for an image index entry.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// Parse a list given as repeated and/or comma-separated values, keeping
    /// order and dropping duplicates.
    pub fn parse_list<S: AsRef<str>>(values: &[S]) -> Result<Vec<Self>> {
        let mut out: Vec<Self> = Vec::new();
        for value in values {
            for part in value.as_ref().split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let p: Self = part.parse()?;
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        Ok(out)
    }
}

impl FromStr for Platform {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let parts: Vec<&str> = s.split('/').collect();
        let valid = |p: &str| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        match parts.as_slice() {
            [os, arch] if valid(os) && valid(arch) => Ok(Self::new(os, arch, None)),
            [os, arch, variant] if valid(os) && valid(arch) && valid(variant) => {
                Ok(Self::new(os, arch, Some(variant)))
            }
            _ => bail!("invalid platform '{s}': expected os/arch[/variant], e.g. linux/arm64"),
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.os, self.arch)?;
        if let Some(v) = &self.variant {
            write!(f, "/{v}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes() {
        let p: Platform = "linux/x86_64".parse().unwrap();
        assert_eq!(p.to_string(), "linux/amd64");
        assert_eq!(p.suffix(), "amd64");
        let p: Platform = "linux/aarch64".parse().unwrap();
        assert_eq!(p, "linux/arm64/v8".parse().unwrap());
        assert_eq!(p.suffix(), "arm64");
        let p: Platform = "linux/armv7".parse().unwrap();
        assert_eq!(p.to_string(), "linux/arm/v7");
        assert_eq!(p.suffix(), "arm-v7");
        let p: Platform = "freebsd/amd64".parse().unwrap();
        assert_eq!(p.suffix(), "freebsd-amd64");
    }

    #[test]
    fn rejects_bad_values() {
        for bad in [
            "amd64",
            "linux/",
            "/amd64",
            "linux/amd64/v1/x",
            "linux/am d64",
        ] {
            assert!(bad.parse::<Platform>().is_err(), "{bad}");
        }
    }

    #[test]
    fn list_splits_commas_and_dedupes() {
        let list =
            Platform::parse_list(&["linux/amd64,linux/arm64", " linux/x86_64 ", ""]).unwrap();
        let names: Vec<String> = list.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["linux/amd64", "linux/arm64"]);
    }

    #[test]
    fn index_json_shape() {
        let p: Platform = "linux/arm/v7".parse().unwrap();
        assert_eq!(
            p.to_json(),
            serde_json::json!({"os": "linux", "architecture": "arm", "variant": "v7"})
        );
        let p: Platform = "linux/amd64".parse().unwrap();
        assert!(p.to_json().get("variant").is_none());
    }

    #[test]
    fn host_is_normalized() {
        let h = Platform::host();
        assert_eq!(h.os, "linux");
        assert!(!h.arch.contains('_'), "{h}");
    }
}
