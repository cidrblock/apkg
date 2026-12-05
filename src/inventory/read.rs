//! Reading installed metadata from disk: dist-info, RECORD, `.pth`,
//! `MANIFEST.json` / `galaxy.yml`, `meta/runtime.yml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// `Name` and `Version` from a dist-info's `METADATA`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistMeta {
    pub name: String,
    pub version: String,
}

/// The `*.dist-info` directories in `site`, sorted.
pub fn dist_infos(site: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(site)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "dist-info") && p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn read_metadata(dist_info: &Path) -> Option<DistMeta> {
    let text = std::fs::read_to_string(dist_info.join("METADATA")).ok()?;
    let mut name = None;
    let mut version = None;
    for line in text.lines() {
        if line.is_empty() {
            break; // headers end at the first blank line
        }
        if let Some(v) = line.strip_prefix("Name:") {
            name = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("Version:") {
            version = Some(v.trim().to_owned());
        }
    }
    Some(DistMeta {
        name: name?,
        version: version?,
    })
}

/// PEP 503 name normalization.
pub fn normalize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// The path field of one `RECORD` line (CSV, possibly quoted).
pub fn record_path(line: &str) -> Option<String> {
    let line = line.trim_end();
    if line.is_empty() {
        return None;
    }
    if let Some(rest) = line.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    out.push('"');
                } else {
                    return Some(out);
                }
            } else {
                out.push(c);
            }
        }
        return None;
    }
    Some(line.split(',').next()?.to_owned())
}

/// The `reference` apkg recorded in `<dist-info>/apkg.json`.
pub fn read_source(dist_info: &Path) -> Option<String> {
    let bytes = std::fs::read(dist_info.join("apkg.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v["reference"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The sys.path entry in a `.pth` file (first line that is not blank, a
/// comment or an `import`).
pub fn pth_entry(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("import "))
}

/// A collection's own metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionMeta {
    pub version: Option<String>,
    pub dependencies: BTreeMap<String, String>,
    pub requires_ansible: Option<String>,
}

pub fn read_collection_meta(dir: &Path) -> Result<CollectionMeta> {
    let mut meta = CollectionMeta::default();
    let manifest = dir.join("MANIFEST.json");
    let galaxy = dir.join("galaxy.yml");
    if manifest.is_file() {
        let bytes = std::fs::read(&manifest)?;
        let v: serde_json::Value =
            serde_json::from_slice(&bytes).context("MANIFEST.json is not valid JSON")?;
        let info = &v["collection_info"];
        meta.version = info["version"].as_str().map(str::to_owned);
        if let Some(deps) = info["dependencies"].as_object() {
            for (k, v) in deps {
                meta.dependencies
                    .insert(k.clone(), v.as_str().unwrap_or("*").to_owned());
            }
        }
    } else if galaxy.is_file() {
        let text = std::fs::read_to_string(&galaxy)?;
        let v: yaml_serde::Value =
            yaml_serde::from_str(&text).context("galaxy.yml is not valid YAML")?;
        meta.version = v.get("version").and_then(|x| x.as_str()).map(str::to_owned);
        if let Some(deps) = v.get("dependencies").and_then(|d| d.as_mapping()) {
            for (k, v) in deps {
                let Some(k) = k.as_str() else { continue };
                let spec = match v {
                    yaml_serde::Value::String(s) => s.clone(),
                    yaml_serde::Value::Number(n) => n.to_string(),
                    _ => "*".to_owned(),
                };
                meta.dependencies.insert(k.to_owned(), spec);
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("meta/runtime.yml"))
        && let Ok(v) = yaml_serde::from_str::<yaml_serde::Value>(&text)
    {
        meta.requires_ansible = v
            .get("requires_ansible")
            .and_then(|x| x.as_str())
            .map(str::to_owned);
    }
    Ok(meta)
}
