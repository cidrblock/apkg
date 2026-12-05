//! What `apkg install` was asked to install.

use anyhow::{Result, bail};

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
    /// `-e DIR`: a local collection checkout, installed editable.
    Editable(std::path::PathBuf),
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
            Self::Editable(dir) => format!("-e {}", dir.display()),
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
