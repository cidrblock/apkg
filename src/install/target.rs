//! What `apkg install` was asked to install.

use anyhow::{Context, Result, bail};

use super::version::VersionSpec;

/// Tag or digest part of a full reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefTag {
    Tag(String),
    Digest(String),
}

impl RefTag {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Tag(t) | Self::Digest(t) => t,
        }
    }
}

/// One install target from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `ns.name`, `ns.name:1.2.0`, `ns.name==1.2.0`, `ns.name:>=1.0,<2`:
    /// a collection in the configured registry.
    Collection {
        namespace: String,
        name: String,
        spec: VersionSpec,
    },
    /// `ee:<name>[:<tag>]`: an EE in the configured registry.
    Ee { name: String, tag: String },
    /// `host[:port]/repo[:tag|@digest]`: the manifest decides whether it
    /// is a collection or an EE.
    Reference {
        host: String,
        repo: String,
        tag: RefTag,
    },
    /// `-e DIR[extras]`: a local collection checkout, installed editable.
    Editable {
        dir: std::path::PathBuf,
        extras: Vec<String>,
    },
    /// `DIR[extras]` (`.`, `./x`, `/abs`, or an existing directory): a
    /// local collection checkout, copied like a released collection.
    Dir {
        dir: std::path::PathBuf,
        extras: Vec<String>,
    },
    /// `ns.name[:spec]` from one source only (`source:` in requirements.yml).
    FromSource {
        source: String,
        namespace: String,
        name: String,
        spec: VersionSpec,
    },
    /// A collection tarball at an `http(s)://` URL.
    Url(String),
    /// A collection tarball on disk (`*.tar.gz`).
    Tarball(std::path::PathBuf),
}

impl Target {
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        if let Some(rest) = raw.strip_prefix("ee:") {
            let (name, tag) = rest.split_once(':').unwrap_or((rest, "latest"));
            if name.is_empty() || name.contains('/') || tag.is_empty() {
                bail!("'{raw}': expected ee:<name>[:<tag>]");
            }
            return Ok(Self::Ee {
                name: name.into(),
                tag: tag.into(),
            });
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            return Ok(Self::Url(raw.into()));
        }
        if raw.ends_with(".tar.gz") {
            return Ok(Self::Tarball(raw.into()));
        }
        if looks_like_dir(raw) {
            let (dir, extras) = split_extras(raw)?;
            return Ok(Self::Dir { dir, extras });
        }
        if raw.contains('/') {
            return parse_reference(raw);
        }
        parse_collection(raw)
    }

    /// How the target reads in messages.
    pub fn label(&self) -> String {
        match self {
            Self::Collection {
                namespace,
                name,
                spec: VersionSpec::Latest,
            } => format!("{namespace}.{name}"),
            Self::Collection {
                namespace,
                name,
                spec,
            } => format!("{namespace}.{name} {spec}"),
            Self::Ee { name, tag } => format!("ee:{name}:{tag}"),
            Self::Reference { host, repo, tag } => match tag {
                RefTag::Tag(t) => format!("{host}/{repo}:{t}"),
                RefTag::Digest(d) => format!("{host}/{repo}@{d}"),
            },
            Self::Editable { dir, extras } => format!("-e {}", with_extras(dir, extras)),
            Self::Dir { dir, extras } => with_extras(dir, extras),
            Self::FromSource {
                source,
                namespace,
                name,
                spec,
            } => match spec {
                VersionSpec::Latest => format!("{namespace}.{name} from {source}"),
                s => format!("{namespace}.{name} {s} from {source}"),
            },
            Self::Url(u) => u.clone(),
            Self::Tarball(p) => p.display().to_string(),
        }
    }
}

impl Target {
    /// A local checkout, editable or copied.
    pub fn is_local_dir(&self) -> bool {
        matches!(self, Self::Editable { .. } | Self::Dir { .. })
    }

    /// `-e DIR[extras]`.
    pub fn editable(raw: &str) -> Result<Self> {
        let (dir, extras) = split_extras(raw.trim())?;
        Ok(Self::Editable { dir, extras })
    }
}

/// A local directory rather than a registry reference: `.`, `..`, a path
/// starting with `./`, `../`, `/` or `~/`, or an existing directory.
fn looks_like_dir(raw: &str) -> bool {
    let path = raw.split_once('[').map_or(raw, |(p, _)| p);
    path == "."
        || path == ".."
        || ["./", "../", "/", "~/"].iter().any(|p| path.starts_with(p))
        || std::path::Path::new(path).is_dir()
}

/// `DIR[a,b]` → (`DIR`, [`a`, `b`]). `~/` is expanded.
fn split_extras(raw: &str) -> Result<(std::path::PathBuf, Vec<String>)> {
    let (path, extras) = match raw.split_once('[') {
        Some((p, rest)) => {
            let inner = rest
                .strip_suffix(']')
                .with_context(|| format!("'{raw}': expected DIR[extra,...]"))?;
            let extras: Vec<String> = inner
                .split(',')
                .map(|e| e.trim().to_owned())
                .filter(|e| !e.is_empty())
                .collect();
            let valid = |e: &String| {
                e.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            };
            if extras.is_empty() || !extras.iter().all(valid) {
                bail!("'{raw}': extras must be names like [test] or [test,lint]");
            }
            (p, extras)
        }
        None => (raw, Vec::new()),
    };
    if path.is_empty() {
        bail!("'{raw}': empty directory");
    }
    let dir = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .context("HOME is not set; cannot expand ~/")?
            .join(rest),
        None => path.into(),
    };
    Ok((dir, extras))
}

fn with_extras(dir: &std::path::Path, extras: &[String]) -> String {
    if extras.is_empty() {
        dir.display().to_string()
    } else {
        format!("{}[{}]", dir.display(), extras.join(","))
    }
}

fn parse_reference(raw: &str) -> Result<Target> {
    let (host, path) = raw.split_once('/').unwrap_or_default();
    if host.is_empty() || path.is_empty() {
        bail!("'{raw}': expected <registry>/<repository>[:<tag>|@<digest>]");
    }
    let (repo, tag) = if let Some((repo, digest)) = path.split_once('@') {
        (repo, RefTag::Digest(digest.into()))
    } else {
        match path.rsplit_once(':') {
            Some((repo, tag)) if !tag.contains('/') => (repo, RefTag::Tag(tag.into())),
            _ => (path, RefTag::Tag("latest".into())),
        }
    };
    if repo.is_empty()
        || repo
            .chars()
            .any(|c| c.is_ascii_uppercase() || c.is_whitespace())
    {
        bail!("'{raw}': repository must be lowercase with no spaces");
    }
    if tag.as_str().is_empty() {
        bail!("'{raw}': empty tag or digest");
    }
    Ok(Target::Reference {
        host: host.into(),
        repo: repo.into(),
        tag,
    })
}

/// Galaxy names: lowercase letters, digits and `_`, starting with a letter.
fn valid_galaxy_name(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn parse_collection(raw: &str) -> Result<Target> {
    let end = raw
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(raw.len());
    let (fqcn, rest) = raw.split_at(end);
    let parts: Vec<&str> = fqcn.split('.').collect();
    let [namespace, name] = parts.as_slice() else {
        bail!(
            "'{raw}': expected namespace.name[:version], ee:<name>[:<tag>], \
             or <registry>/<repository>[:<tag>]"
        );
    };
    if !valid_galaxy_name(namespace) || !valid_galaxy_name(name) {
        bail!("'{raw}': collection names are lowercase letters, digits and '_'");
    }
    let spec_text = rest
        .strip_prefix("==")
        .or_else(|| rest.strip_prefix(':'))
        .unwrap_or(rest);
    Ok(Target::Collection {
        namespace: (*namespace).into(),
        name: (*name).into(),
        spec: VersionSpec::parse(spec_text)?,
    })
}
