//! `requirements.yml` (`apkg install -r FILE`), in the format
//! `ansible-galaxy` reads, so one file works with both tools.
//!
//! ```yaml
//! collections:
//!   - cisco.ios                       # newest release
//!   - name: ansible.utils
//!     version: ">=6.0.0,<7.0.0"       # range, exact version, or "*"
//!   - name: quay.io/me/collections/acme/demo:1.0.0   # full reference
//!     type: oci
//! roles: []                           # not installed by apkg; warned
//! ```
//!
//! `type` absent, `galaxy` or `oci`: looked up in the sources (`source`
//! picks one). `file` / `url`: a collection tarball. `dir`: a local
//! checkout, copied. `signatures` is ignored with a warning; `git` and
//! `subdirs` are errors.

use std::path::Path;

use anyhow::{Context, Result, bail};
use yaml_serde::Value;

use super::target::Target;

/// Collections listed in a requirements file, plus anything ignored.
#[derive(Debug, Default, PartialEq)]
pub struct Requirements {
    pub targets: Vec<Target>,
    pub warnings: Vec<String>,
}

/// Read and parse `path`.
pub fn read(path: &Path) -> Result<Requirements> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

/// Parse requirements YAML.
pub fn parse(text: &str) -> Result<Requirements> {
    let doc: Value = yaml_serde::from_str(text).context("not valid YAML")?;
    let mut out = Requirements::default();
    let map = match doc {
        Value::Null => return Ok(out),
        Value::Sequence(_) => {
            bail!(
                "this is a roles-only requirements file (a top-level list); apkg installs collections, listed under 'collections:'"
            )
        }
        Value::Mapping(m) => m,
        _ => bail!("expected a mapping with a 'collections' list"),
    };
    for (key, value) in &map {
        match key.as_str() {
            Some("collections") => {}
            Some("roles") => {
                if value.as_sequence().is_some_and(|s| !s.is_empty()) {
                    out.warnings
                        .push("roles: apkg does not install roles; skipped".into());
                }
            }
            _ => bail!(
                "unexpected top-level key {}; expected 'collections' (and 'roles')",
                describe(key)
            ),
        }
    }
    let Some(list) = map.get("collections") else {
        return Ok(out);
    };
    let entries = match list {
        Value::Null => return Ok(out),
        Value::Sequence(s) => s,
        _ => bail!("'collections' must be a list"),
    };
    for (i, entry) in entries.iter().enumerate() {
        let target = entry_target(entry, &mut out.warnings)
            .with_context(|| format!("collections entry {}", i + 1))?;
        out.targets.push(target);
    }
    Ok(out)
}

fn entry_target(entry: &Value, warnings: &mut Vec<String>) -> Result<Target> {
    let entry = match entry {
        Value::String(s) => return collection_target(s),
        Value::Mapping(m) => m,
        _ => bail!("expected a collection name or a mapping with 'name'"),
    };
    let field = |k: &str| -> Result<Option<String>> {
        match entry.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_owned())),
            // `version: 1.0` reads as a number; ansible-galaxy accepts it.
            Some(Value::Number(n)) => Ok(Some(n.to_string())),
            Some(_) => bail!("'{k}' must be a string"),
        }
    };
    let name = field("name")?.context("missing 'name'")?;
    for (key, _) in entry {
        match key.as_str() {
            Some("name" | "version" | "type" | "source") => {}
            Some("signatures") => {
                warnings.push(format!("{name}: 'signatures' is not checked yet; ignored"))
            }
            _ => bail!("{name}: unexpected key {}", describe(key)),
        }
    }
    let version = field("version")?.filter(|v| !v.is_empty() && v != "*");
    let source = field("source")?.filter(|s| !s.is_empty());
    match field("type")?.as_deref() {
        None | Some("galaxy" | "oci") => {}
        Some(t @ ("url" | "file" | "dir")) => {
            if version.is_some() || source.is_some() {
                bail!("{name}: a type {t} entry takes no 'version' or 'source'");
            }
            return Ok(match t {
                "url" => Target::Url(name),
                "file" => Target::Tarball(name.into()),
                _ => Target::Dir {
                    dir: name.into(),
                    extras: Vec::new(),
                },
            });
        }
        Some(t) => bail!(
            "{name}: type '{t}' is not supported \
             (use type: dir, or apkg install -e <dir> for an editable checkout)"
        ),
    }
    if let Some(source) = source {
        if name.contains('/') {
            bail!("{name}: a full reference names its registry; drop 'source'");
        }
        let raw = match &version {
            Some(v) => format!("{name}:{v}"),
            None => name.clone(),
        };
        return match collection_target(&raw)? {
            Target::Collection {
                namespace,
                name,
                spec,
            } => Ok(Target::FromSource {
                source,
                namespace,
                name,
                spec,
            }),
            _ => bail!("{name}: 'source' needs a namespace.name"),
        };
    }
    if name.contains('/') {
        if version.is_some() {
            bail!("{name}: a full reference carries its own tag; drop 'version'");
        }
        return match Target::parse(&name)? {
            t @ Target::Reference { .. } => Ok(t),
            _ => bail!("{name}: expected a collection"),
        };
    }
    match version {
        Some(v) => collection_target(&format!("{name}:{v}")),
        None => collection_target(&name),
    }
}

/// `ns.name[:spec]`, refusing EEs: ansible-galaxy would reject them.
fn collection_target(raw: &str) -> Result<Target> {
    match Target::parse(raw)? {
        Target::Ee { .. } => bail!("'{raw}': EEs cannot be listed in requirements.yml"),
        t => Ok(t),
    }
}

fn describe(key: &Value) -> String {
    match key.as_str() {
        Some(s) => format!("'{s}'"),
        None => "(not a string)".into(),
    }
}
