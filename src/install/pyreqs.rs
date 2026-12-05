//! Python requirements declared by a collection, turned into wheel
//! `Requires-Dist` lines.
//!
//! Sources, first match wins:
//! 1. `meta/execution-environment.yml` `dependencies.python`: a file in the
//!    collection, or an inline list.
//! 2. `requirements.txt` at the collection root.
//! 3. `pyproject.toml` `[project] dependencies`.
//!
//! pip options (`--index-url`, `-e`, `-c`, ...), bare URLs and local paths
//! cannot be wheel metadata; they are dropped with a warning. `-r` includes
//! are followed inside the archive.

use std::collections::BTreeSet;

use super::archive::{Archive, clean_path, resolve_link};

/// Python requirements found in a collection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PythonRequirements {
    /// Where they came from (`requirements.txt`, ...); `None` if nowhere.
    pub source: Option<String>,
    /// PEP 508 requirement strings, de-duplicated, in file order.
    pub requires: Vec<String>,
    /// Lines that were dropped, with the reason.
    pub warnings: Vec<String>,
}

/// Find and parse the collection's Python requirements.
pub fn extract(archive: &Archive) -> PythonRequirements {
    let mut out = PythonRequirements::default();
    if let Some(found) = from_ee_meta(archive, &mut out) {
        out.source = Some(found);
    } else if archive.has("requirements.txt") {
        let mut seen = BTreeSet::new();
        read_requirements(archive, "requirements.txt", &mut out, &mut seen);
        out.source = Some("requirements.txt".into());
    } else if let Some(deps) = pyproject_dependencies(archive) {
        for d in deps {
            push(&mut out, &d, "pyproject.toml");
        }
        out.source = Some("pyproject.toml".into());
    }
    out
}

/// The requirements of optional group `extra` (`-e '.[test]'`), looked up
/// as ade does: `<extra>-requirements.txt`, then `requirements-<extra>.txt`,
/// then `[project.optional-dependencies] <extra>` in `pyproject.toml`.
/// `None` if the collection has none of them.
pub fn extra(archive: &Archive, extra: &str) -> Option<PythonRequirements> {
    let mut out = PythonRequirements::default();
    for file in [
        format!("{extra}-requirements.txt"),
        format!("requirements-{extra}.txt"),
    ] {
        if archive.has(&file) {
            let mut seen = BTreeSet::new();
            read_requirements(archive, &file, &mut out, &mut seen);
            out.source = Some(file);
            return Some(out);
        }
    }
    let text = archive.text("pyproject.toml")?;
    let doc: toml::Table = toml::from_str(&text).ok()?;
    let deps = doc
        .get("project")?
        .get("optional-dependencies")?
        .get(extra)?
        .as_array()?;
    for d in deps.iter().filter_map(|d| d.as_str()) {
        push(&mut out, d, "pyproject.toml");
    }
    out.source = Some(format!("pyproject.toml [{extra}]"));
    Some(out)
}

/// `meta/execution-environment.yml` (or `.yaml`). Returns the source
/// description when it named Python dependencies.
fn from_ee_meta(archive: &Archive, out: &mut PythonRequirements) -> Option<String> {
    let (meta_path, text) = [
        "meta/execution-environment.yml",
        "meta/execution-environment.yaml",
    ]
    .iter()
    .find_map(|p| archive.text(p).map(|t| (*p, t)))?;
    let doc: yaml_serde::Value = match yaml_serde::from_str(&text) {
        Ok(d) => d,
        Err(e) => {
            out.warnings
                .push(format!("{meta_path}: not valid YAML ({e})"));
            return None;
        }
    };
    let python = doc.get("dependencies")?.get("python")?;
    if let Some(file) = python.as_str() {
        let path = match clean_path(file) {
            Ok(p) => p,
            Err(e) => {
                out.warnings.push(format!("{meta_path}: {e}"));
                return None;
            }
        };
        if !archive.has(&path) {
            out.warnings.push(format!(
                "{meta_path}: python file '{path}' is not in the collection"
            ));
            return None;
        }
        let mut seen = BTreeSet::new();
        read_requirements(archive, &path, out, &mut seen);
        return Some(path);
    }
    let list = python.as_sequence()?;
    for item in list {
        match item.as_str() {
            Some(line) => parse_line(archive, meta_path, line, out, &mut BTreeSet::new()),
            None => out
                .warnings
                .push(format!("{meta_path}: non-string python dependency ignored")),
        }
    }
    Some(format!("{meta_path} (inline)"))
}

fn pyproject_dependencies(archive: &Archive) -> Option<Vec<String>> {
    let text = archive.text("pyproject.toml")?;
    let doc: toml::Table = toml::from_str(&text).ok()?;
    let deps = doc.get("project")?.get("dependencies")?.as_array()?;
    Some(
        deps.iter()
            .filter_map(|d| d.as_str().map(str::to_owned))
            .collect(),
    )
}

/// Parse a requirements file, following `-r` includes. `seen` guards
/// against include cycles.
fn read_requirements(
    archive: &Archive,
    path: &str,
    out: &mut PythonRequirements,
    seen: &mut BTreeSet<String>,
) {
    if !seen.insert(path.to_owned()) {
        return;
    }
    let Some(text) = archive.text(path) else {
        out.warnings.push(format!("{path}: not in the collection"));
        return;
    };
    for line in logical_lines(&text) {
        parse_line(archive, path, &line, out, seen);
    }
}

/// Join `\` continuations and strip comments.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        if let Some(stripped) = raw.strip_suffix('\\') {
            current.push_str(stripped);
            current.push(' ');
            continue;
        }
        current.push_str(raw);
        let line = strip_comment(&current).trim().to_owned();
        if !line.is_empty() {
            lines.push(line);
        }
        current.clear();
    }
    let line = strip_comment(&current).trim().to_owned();
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// pip treats `#` as a comment at line start or after whitespace.
fn strip_comment(line: &str) -> &str {
    if line.trim_start().starts_with('#') {
        return "";
    }
    match line.find(" #").or_else(|| line.find("\t#")) {
        Some(i) => &line[..i],
        None => line,
    }
}

fn parse_line(
    archive: &Archive,
    file: &str,
    line: &str,
    out: &mut PythonRequirements,
    seen: &mut BTreeSet<String>,
) {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return;
    }
    if let Some(include) = include_target(line) {
        match resolve_link(file, include) {
            Some(p) => read_requirements(archive, &p, out, seen),
            None => out.warnings.push(format!(
                "{file}: include '{include}' is outside the collection"
            )),
        }
        return;
    }
    if line.starts_with('-') {
        out.warnings
            .push(format!("{file}: pip option '{line}' ignored"));
        return;
    }
    // Per-requirement options such as `--hash=sha256:...`.
    let req = line.split(" --").next().unwrap_or(line).trim();
    push(out, req, file);
}

fn include_target(line: &str) -> Option<&str> {
    for flag in ["--requirement=", "--requirement ", "-r "] {
        if let Some(rest) = line.strip_prefix(flag) {
            return Some(rest.trim());
        }
    }
    line.strip_prefix("-r")
        .filter(|r| !r.is_empty())
        .map(str::trim)
}

/// Add a requirement if it looks like PEP 508 (`name[extras] spec; marker`
/// or `name @ url`). Bare URLs and paths are dropped.
fn push(out: &mut PythonRequirements, req: &str, file: &str) {
    // Continuation lines leave runs of spaces; metadata wants one.
    let req = req.split_whitespace().collect::<Vec<_>>().join(" ");
    let req = req.as_str();
    let starts_ok = req
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    // A URL is fine only as `name @ url`.
    let bare_url = req.contains("://")
        && !req
            .split_once('@')
            .is_some_and(|(name, _)| is_name_with_extras(name.trim()));
    if !starts_ok || bare_url {
        out.warnings.push(format!(
            "{file}: '{req}' is not a package requirement; ignored"
        ));
        return;
    }
    if !out.requires.iter().any(|r| r == req) {
        out.requires.push(req.to_owned());
    }
}

/// `name` or `name[extra,...]` per PEP 508.
fn is_name_with_extras(s: &str) -> bool {
    let name = s.split_once('[').map(|(n, _)| n).unwrap_or(s);
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
