//! PEP 427 wheel synthesized from a collection archive.
//!
//! The wheel installs the collection to
//! `site-packages/ansible_collections/<ns>/<name>/`, where ansible-core
//! finds it, and declares the collection's Python requirements (and its
//! `requires_ansible` as `ansible-core`) as `Requires-Dist`, so pip or uv
//! resolve them in the same pass as everything else in the environment.
//!
//! Collection-to-collection dependencies are deliberately **not**
//! `Requires-Dist`: apkg resolves those itself against the registry and
//! installs every collection wheel by file path, so a collection name is
//! never looked up on PyPI (see docs/src/content/docs/design/install.md).

use std::io::{Cursor, Write};

use anyhow::{Context, Result};
use base64::Engine;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use super::archive::Archive;
use super::pyreqs::PythonRequirements;
use super::version::to_pep440;

/// Where a wheel's collection came from, recorded in
/// `<dist-info>/apkg.json`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Source {
    pub reference: String,
    pub digest: String,
}

/// A synthesized wheel.
#[derive(Debug, Clone)]
pub struct Wheel {
    /// `ansible_collection_<ns>_<name>-<version>-py3-none-any.whl`
    pub file_name: String,
    /// Distribution name, `ansible-collection-<ns>-<name>`.
    pub name: String,
    /// PEP 440 version.
    pub version: String,
    pub requires: Vec<String>,
    pub bytes: Vec<u8>,
}

/// PEP 503-normalized distribution name for a collection.
pub fn distribution_name(namespace: &str, name: &str) -> String {
    normalize(&format!("ansible-collection-{namespace}-{name}"))
}

fn normalize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Build the wheel. `warnings` collects anything dropped on the way.
pub fn build(
    archive: &Archive,
    python: &PythonRequirements,
    source: &Source,
    warnings: &mut Vec<String>,
) -> Result<Wheel> {
    build_with(archive, python, source, Payload::Files, warnings)
}

/// Build an editable wheel for a local checkout: no collection files, only
/// `<dist>.pth`, which puts `path_entry` on `sys.path`. `path_entry` holds
/// `ansible_collections/<ns>/<name>` leading to the checkout, so
/// ansible-core (which scans `sys.path`) and Python see the live sources.
///
/// The version carries the PEP 440 local label `editable` (`1.2.0+editable`)
/// so pip/uv treat switching between an editable and a regular install of
/// the same release as a change, not as "already satisfied".
pub fn build_editable(
    archive: &Archive,
    python: &PythonRequirements,
    source: &Source,
    path_entry: &str,
    warnings: &mut Vec<String>,
) -> Result<Wheel> {
    if path_entry.contains(['\n', '\r']) {
        anyhow::bail!("path '{path_entry}' contains a line break; it cannot go in a .pth file");
    }
    build_with(
        archive,
        python,
        source,
        Payload::Pth(path_entry.to_owned()),
        warnings,
    )
}

enum Payload {
    /// Every collection file, under `ansible_collections/<ns>/<name>/`.
    Files,
    /// One `.pth` line.
    Pth(String),
}

fn build_with(
    archive: &Archive,
    python: &PythonRequirements,
    source: &Source,
    payload: Payload,
    warnings: &mut Vec<String>,
) -> Result<Wheel> {
    let info = &archive.info;
    let semver = semver::Version::parse(&info.version).with_context(|| {
        format!(
            "{}: version '{}' is not SemVer",
            archive.fqcn(),
            info.version
        )
    })?;
    let mut version = to_pep440(&semver)?;
    if matches!(payload, Payload::Pth(_)) {
        version.push(if version.contains('+') { '.' } else { '+' });
        version.push_str("editable");
    }
    let name = distribution_name(&info.namespace, &info.name);
    let escaped = name.replace('-', "_");
    let dist_info = format!("{escaped}-{version}.dist-info");
    let file_name = format!("{escaped}-{version}-py3-none-any.whl");

    let mut requires = Vec::new();
    if let Some(core) = requires_ansible(archive, warnings) {
        requires.push(core);
    }
    for r in &python.requires {
        if !requires.contains(r) {
            requires.push(r.clone());
        }
    }

    let mut entries: Vec<(String, Vec<u8>, u32)> = match payload {
        Payload::Files => {
            let prefix = format!("ansible_collections/{}/{}", info.namespace, info.name);
            archive
                .files
                .iter()
                .map(|(path, f)| (format!("{prefix}/{path}"), f.data.clone(), f.mode))
                .collect()
        }
        Payload::Pth(line) => vec![(
            format!("{escaped}.pth"),
            format!("{line}\n").into_bytes(),
            0o644,
        )],
    };
    let metadata = metadata(archive, &name, &version, &requires);
    entries.push((
        format!("{dist_info}/METADATA"),
        metadata.into_bytes(),
        0o644,
    ));
    entries.push((
        format!("{dist_info}/WHEEL"),
        WHEEL.as_bytes().to_vec(),
        0o644,
    ));
    entries.push((
        format!("{dist_info}/apkg.json"),
        serde_json::to_vec_pretty(source)?,
        0o644,
    ));
    let record = record(&entries, &dist_info);
    entries.push((format!("{dist_info}/RECORD"), record.into_bytes(), 0o644));

    let bytes = zip_entries(&entries)?;
    Ok(Wheel {
        file_name,
        name,
        version,
        requires,
        bytes,
    })
}

const WHEEL: &str =
    "Wheel-Version: 1.0\nGenerator: apkg\nRoot-Is-Purelib: true\nTag: py3-none-any\n";

/// `requires_ansible` from `meta/runtime.yml` as an `ansible-core`
/// requirement, if it is a plain PEP 440 specifier.
fn requires_ansible(archive: &Archive, warnings: &mut Vec<String>) -> Option<String> {
    let text = archive.text("meta/runtime.yml")?;
    let doc: yaml_serde::Value = yaml_serde::from_str(&text).ok()?;
    let spec = doc.get("requires_ansible")?.as_str()?.replace(' ', "");
    let valid = spec.starts_with(['<', '>', '=', '!', '~'])
        && spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "<>=!~.,*".contains(c));
    if valid {
        Some(format!("ansible-core{spec}"))
    } else {
        warnings.push(format!(
            "meta/runtime.yml: requires_ansible '{spec}' is not a version specifier; ignored"
        ));
        None
    }
}

/// Core metadata 2.1.
fn metadata(archive: &Archive, name: &str, version: &str, requires: &[String]) -> String {
    let info = &archive.info;
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut m = String::new();
    m.push_str("Metadata-Version: 2.1\n");
    m.push_str(&format!("Name: {name}\n"));
    m.push_str(&format!("Version: {version}\n"));
    let summary = info
        .description
        .as_deref()
        .map(one_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Ansible collection {}", archive.fqcn()));
    m.push_str(&format!("Summary: {summary}\n"));
    if !info.authors.is_empty() {
        m.push_str(&format!("Author: {}\n", one_line(&info.authors.join(", "))));
    }
    if !info.license.is_empty() {
        m.push_str(&format!("License: {}\n", info.license.join(" OR ")));
    }
    if !info.tags.is_empty() {
        m.push_str(&format!("Keywords: {}\n", info.tags.join(",")));
    }
    for (label, url) in [
        ("Homepage", &info.homepage),
        ("Documentation", &info.documentation),
        ("Repository", &info.repository),
        ("Issues", &info.issues),
    ] {
        if let Some(u) = url.as_deref().filter(|u| !u.is_empty()) {
            m.push_str(&format!("Project-URL: {label}, {}\n", one_line(u)));
        }
    }
    for r in requires {
        m.push_str(&format!("Requires-Dist: {r}\n"));
    }
    let readme = archive.text(info.readme.as_deref().unwrap_or("README.md"));
    if let Some(body) = readme {
        m.push_str("Description-Content-Type: text/markdown\n\n");
        m.push_str(&body);
        if !body.ends_with('\n') {
            m.push('\n');
        }
    }
    m
}

/// `RECORD`: `path,sha256=<urlsafe-b64-nopad>,size` per file, then the
/// RECORD itself with no hash. Paths with `,` or `"` are CSV-quoted.
fn record(entries: &[(String, Vec<u8>, u32)], dist_info: &str) -> String {
    let mut out = String::new();
    for (path, data, _) in entries {
        let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(data));
        out.push_str(&format!("{},sha256={hash},{}\n", csv(path), data.len()));
    }
    out.push_str(&format!("{},,\n", csv(&format!("{dist_info}/RECORD"))));
    out
}

fn csv(field: &str) -> String {
    if field.contains([',', '"', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

/// Deterministic zip: fixed timestamps, entries in the given order, the
/// dist-info last (as PEP 427 recommends).
fn zip_entries(entries: &[(String, Vec<u8>, u32)]) -> Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, data, mode) in entries {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(DateTime::default())
            .unix_permissions(mode | 0o600);
        zip.start_file(path.as_str(), options)?;
        zip.write_all(data)?;
    }
    Ok(zip.finish()?.into_inner())
}
