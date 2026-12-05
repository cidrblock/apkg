//! `ade inspect`: every installed collection's `MANIFEST.json`, keyed by
//! FQCN, with `collection_info.requirements` filled from its
//! `*requirements*.txt` and `bindep.txt` files, as ade prints it.

use std::path::Path;

use anyhow::Result;
use serde_json::{Map, Value, json};

use crate::inventory::{Inventory, Location};

pub fn inspect(venv: &Path) -> Result<Value> {
    let inv = Inventory::scan(Location::Venv(venv.to_path_buf()))?;
    let mut out = Map::new();
    for c in &inv.collections {
        let Some(mut manifest) = manifest(&c.path) else {
            continue;
        };
        let info = manifest
            .as_object_mut()
            .map(|m| m.entry("collection_info").or_insert_with(|| json!({})));
        if let Some(Value::Object(info)) = info {
            info.insert("requirements".into(), requirements(&c.path));
        }
        out.insert(c.fqcn.clone(), manifest);
    }
    Ok(Value::Object(out))
}

/// `MANIFEST.json`, or for a checkout (editable) its `galaxy.yml` as
/// `collection_info`.
fn manifest(dir: &Path) -> Option<Value> {
    if let Ok(text) = std::fs::read_to_string(dir.join("MANIFEST.json")) {
        return serde_json::from_str(&text).ok();
    }
    let text = std::fs::read_to_string(dir.join("galaxy.yml")).ok()?;
    let galaxy: yaml_serde::Value = yaml_serde::from_str(&text).ok()?;
    let info = serde_json::to_value(galaxy).ok()?;
    Some(json!({ "collection_info": info }))
}

fn requirements(dir: &Path) -> Value {
    let mut python = Map::new();
    let mut system: Vec<Value> = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort();
    for f in files.iter().filter(|f| f.is_file()) {
        let (Some(name), Some(stem)) = (
            f.file_name().and_then(|n| n.to_str()),
            f.file_stem().and_then(|n| n.to_str()),
        ) else {
            continue;
        };
        if !name.ends_with(".txt") {
            continue;
        }
        let lines = || -> Vec<Value> {
            std::fs::read_to_string(f)
                .unwrap_or_default()
                .lines()
                .map(|l| Value::String(l.to_owned()))
                .collect()
        };
        if name.contains("requirements") {
            python.insert(stem.to_owned(), Value::Array(lines()));
        }
        if stem == "bindep" {
            system.extend(lines());
        }
    }
    json!({ "python": python, "system": system })
}
