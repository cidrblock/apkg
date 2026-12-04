//! `catalog.json` types, sentinel parsing and summary annotations.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const BEGIN: &str = "---BEGIN_APKG_INTROSPECT---";
pub const END: &str = "---END_APKG_INTROSPECT---";

/// Introspection script embedded at compile time.
pub const INTROSPECT_PY: &str = include_str!("../scripts/introspect.py");

/// Catalog of an execution environment's content (schema 1.0).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct EeCatalog {
    pub schema_version: String,
    pub collected_at: String,
    pub os: OsInfo,
    pub python: PythonInfo,
    pub ansible: AnsibleInfo,
    #[serde(default)]
    pub system_packages: Vec<Package>,
    /// `os/arch[/variant]` the image was built for; set by apkg for
    /// multi-platform builds, absent for native ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct OsInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub pretty_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PythonInfo {
    pub version: String,
    #[serde(default)]
    pub packages: Vec<Package>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Package {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AnsibleInfo {
    #[serde(default)]
    pub core_version: String,
    #[serde(default)]
    pub collections: Vec<InstalledCollection>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct InstalledCollection {
    pub namespace: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub path: String,
}

/// Extract the catalog from script output, ignoring anything (MOTD, banners,
/// warnings) outside the sentinel markers.
pub fn parse_introspection(stdout: &str) -> Result<EeCatalog> {
    let start = stdout
        .rfind(BEGIN)
        .context("introspection output has no begin marker")?
        + BEGIN.len();
    let len = stdout[start..]
        .find(END)
        .context("introspection output has no end marker")?;
    let json = stdout[start..start + len].trim();
    let catalog: EeCatalog =
        serde_json::from_str(json).context("introspection output is not a valid catalog")?;
    if !catalog.schema_version.starts_with("1.") {
        bail!(
            "unsupported catalog schema_version '{}'",
            catalog.schema_version
        );
    }
    Ok(catalog)
}

/// Summary annotations for the EE image manifest.
///
/// The collection list is `ns.name:version` comma-separated; if it would
/// exceed `max_collections` bytes it is cut at a whole entry and a
/// `.collections.truncated` annotation is set (the referrer keeps the full list).
pub fn summary_annotations(
    catalog: &EeCatalog,
    prefix: &str,
    max_collections: usize,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut put = |key: &str, value: &str| {
        if !value.is_empty() {
            out.insert(format!("{prefix}.{key}"), value.to_owned());
        }
    };
    put("catalog.schema-version", &catalog.schema_version);
    put("ansible-core.version", &catalog.ansible.core_version);
    put("python.version", &catalog.python.version);
    put("os", &catalog.os.pretty_name);
    put(
        "collections.count",
        &catalog.ansible.collections.len().to_string(),
    );

    let mut list = String::new();
    let mut truncated = false;
    for c in &catalog.ansible.collections {
        let entry = format!("{}.{}:{}", c.namespace, c.name, c.version);
        let needed = entry.len() + usize::from(!list.is_empty());
        if list.len() + needed > max_collections {
            truncated = true;
            break;
        }
        if !list.is_empty() {
            list.push(',');
        }
        list.push_str(&entry);
    }
    put("collections", &list);
    if truncated {
        put("collections.truncated", "true");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> EeCatalog {
        EeCatalog {
            platform: None,
            schema_version: "1.0".into(),
            collected_at: "2026-12-04T17:00:00Z".into(),
            os: OsInfo {
                name: "Red Hat Enterprise Linux".into(),
                version_id: "9.5".into(),
                pretty_name: "Red Hat Enterprise Linux 9.5 (Plow)".into(),
            },
            python: PythonInfo {
                version: "3.11.9".into(),
                packages: vec![Package {
                    name: "ansible-core".into(),
                    version: "2.18.1".into(),
                }],
            },
            ansible: AnsibleInfo {
                core_version: "2.18.1".into(),
                collections: vec![
                    InstalledCollection {
                        namespace: "amazon".into(),
                        name: "aws".into(),
                        version: "10.1.0".into(),
                        path: "/x".into(),
                    },
                    InstalledCollection {
                        namespace: "ansible".into(),
                        name: "utils".into(),
                        version: "5.1.2".into(),
                        path: "/y".into(),
                    },
                ],
            },
            system_packages: vec![],
        }
    }

    #[test]
    fn parses_design_document_example_with_noise() {
        let json = serde_json::to_string(&sample()).unwrap();
        let out = format!("Welcome to RHEL!\nmotd {BEGIN}\n{BEGIN}\n{json}\n{END}\ntrailing");
        assert_eq!(parse_introspection(&out).unwrap(), sample());
    }

    #[test]
    fn rejects_missing_markers_and_bad_schema() {
        assert!(parse_introspection("nothing").is_err());
        assert!(parse_introspection(&format!("{BEGIN}\n{{}}")).is_err());
        let mut c = sample();
        c.schema_version = "2.0".into();
        let out = format!("{BEGIN}{}{END}", serde_json::to_string(&c).unwrap());
        assert!(parse_introspection(&out).is_err());
    }

    #[test]
    fn summary_annotations_full() {
        let a = summary_annotations(&sample(), "io.ansible.ee", 8192);
        assert_eq!(a["io.ansible.ee.ansible-core.version"], "2.18.1");
        assert_eq!(
            a["io.ansible.ee.collections"],
            "amazon.aws:10.1.0,ansible.utils:5.1.2"
        );
        assert_eq!(a["io.ansible.ee.collections.count"], "2");
        assert!(!a.contains_key("io.ansible.ee.collections.truncated"));
    }

    #[test]
    fn summary_annotations_truncate_at_entry() {
        let a = summary_annotations(&sample(), "p", 20);
        assert_eq!(a["p.collections"], "amazon.aws:10.1.0");
        assert_eq!(a["p.collections.truncated"], "true");
    }

    #[test]
    fn embedded_script_uses_same_markers() {
        assert!(INTROSPECT_PY.contains(BEGIN));
        assert!(INTROSPECT_PY.contains(END));
    }
}
