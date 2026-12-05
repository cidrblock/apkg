//! Where collections named by `ns.name` (and dependencies) are looked up:
//! an ordered list of OCI registries and Galaxy servers.
//!
//! For each collection, the sources that pin its namespace (if any do)
//! are the only candidates; otherwise every unpinned source, in order. The
//! first source that has the collection at all decides its version: a
//! later source is never consulted for a higher one, so a public server
//! cannot shadow a private collection (see docs/src/content/docs/design/install.md, "Sources").

use anyhow::{Context, Result, bail};

use super::cache::Cache;
use super::resolve::{Fetch, Fetched};
use super::version::VersionSpec;
use crate::config::{Config, Registry, SourceConfig, SourceKind};
use crate::galaxy::{self, ansible_cfg};

mod galaxy_source;
mod registry_source;

pub use galaxy_source::GalaxySource;
pub use registry_source::RegistrySource;
#[cfg(test)]
pub use registry_source::fallback_prefix;

/// What one source says about a collection.
pub enum Lookup {
    Found(Box<Fetched>),
    /// Not there; the reason, for the final error.
    Missing(String),
    /// Not usable (a registry slot with no registry configured).
    Skip,
}

pub enum Kind<'a> {
    Registry(RegistrySource<'a>),
    Galaxy(GalaxySource<'a>),
}

pub struct Source<'a> {
    pub name: String,
    pub kind: Kind<'a>,
    /// Pinned namespaces; empty for none.
    pub namespaces: Vec<String>,
}

impl Source<'_> {
    async fn lookup(&self, ns: &str, name: &str, spec: &VersionSpec) -> Result<Lookup> {
        match &self.kind {
            Kind::Registry(r) => r.lookup(ns, name, spec).await,
            Kind::Galaxy(g) => g.lookup(ns, name, spec).await,
        }
    }
}

pub struct Sources<'a> {
    pub list: Vec<Source<'a>>,
}

/// What to build the list from.
pub struct Settings<'a> {
    pub config: &'a Config,
    pub cache: &'a Cache,
    /// `--registry` / `APKG_REGISTRY` / `[registry] url`.
    pub registry: Option<&'a Registry>,
    /// `--server NAME|URL`: use only this source.
    pub server: Option<&'a str>,
    pub ansible: &'a ansible_cfg::Inputs,
}

impl<'a> Sources<'a> {
    pub fn new(s: &Settings<'a>) -> Result<Self> {
        let mut list = if s.config.sources.is_empty() {
            let mut l = vec![Source {
                name: s.registry.map_or("registry".into(), |r| r.host.clone()),
                kind: Kind::Registry(RegistrySource::new(s.config, s.cache, s.registry)?),
                namespaces: Vec::new(),
            }];
            l.extend(ansible_sources(s)?);
            l
        } else {
            let mut l = Vec::new();
            for c in &s.config.sources {
                l.extend(configured(s, c)?);
            }
            l
        };
        if let Some(server) = s.server {
            list = vec![pick_server(s, list, server)?];
        }
        Ok(Self { list })
    }

    /// With no configured registry, dependencies of a collection named by
    /// full reference are looked up beside it (first registry source).
    pub fn learn_fallback(&mut self, reg: &Registry, repo: &str, f: &Fetched) -> Result<()> {
        for s in &mut self.list {
            if let Kind::Registry(r) = &mut s.kind {
                return r.learn_fallback(reg, repo, f);
            }
        }
        Ok(())
    }

    /// The source called `name` (or with that URL), for `source:` in
    /// requirements.yml; a URL not in the list becomes a Galaxy server.
    pub fn named(&self, s: &Settings<'a>, name: &str) -> Result<Sources<'a>> {
        let list = Sources::new(&Settings { server: None, ..*s })?.list;
        Ok(Sources {
            list: vec![pick_server(s, list, name)?],
        })
    }

    pub(crate) fn candidates(&self, ns: &str) -> Vec<&Source<'a>> {
        let pinned: Vec<_> = self
            .list
            .iter()
            .filter(|s| s.namespaces.iter().any(|n| n == ns))
            .collect();
        if !pinned.is_empty() {
            return pinned;
        }
        self.list
            .iter()
            .filter(|s| s.namespaces.is_empty())
            .collect()
    }
}

impl Fetch for Sources<'_> {
    async fn fetch(&self, namespace: &str, name: &str, spec: &VersionSpec) -> Result<Fetched> {
        let mut why = Vec::new();
        for s in self.candidates(namespace) {
            match s.lookup(namespace, name, spec).await? {
                Lookup::Found(f) => return Ok(*f),
                Lookup::Missing(reason) => why.push(format!("{}: {reason}", s.name)),
                Lookup::Skip => {}
            }
        }
        if why.is_empty() {
            bail!("{namespace}.{name}: no source to look it up in");
        }
        bail!("{namespace}.{name} not found ({})", why.join("; "))
    }
}

fn ansible_sources<'a>(s: &Settings<'a>) -> Result<Vec<Source<'a>>> {
    ansible_cfg::servers(s.ansible)
        .context("reading Galaxy servers from ansible.cfg")?
        .into_iter()
        .map(|server| galaxy(s, server, Vec::new()))
        .collect()
}

fn galaxy<'a>(s: &Settings<'a>, server: galaxy::Server, ns: Vec<String>) -> Result<Source<'a>> {
    Ok(Source {
        name: server.name.clone(),
        kind: Kind::Galaxy(GalaxySource::new(server, s.cache)?),
        namespaces: ns,
    })
}

fn configured<'a>(s: &Settings<'a>, c: &SourceConfig) -> Result<Vec<Source<'a>>> {
    let url = || {
        c.url
            .clone()
            .with_context(|| format!("[[source]] of type {:?} needs a url", c.kind))
    };
    match c.kind {
        SourceKind::AnsibleCfg => {
            if c.url.is_some() || c.token_env.is_some() {
                bail!(
                    "[[source]] type ansible-cfg takes its servers from ansible.cfg; drop url/token_env"
                );
            }
            let mut l = ansible_sources(s)?;
            for src in &mut l {
                src.namespaces = c.namespaces.clone();
            }
            Ok(l)
        }
        SourceKind::Registry => {
            let reg = Registry::parse(&url()?, c.insecure)?;
            Ok(vec![Source {
                name: c.name.clone().unwrap_or_else(|| reg.host.clone()),
                kind: Kind::Registry(RegistrySource::new(s.config, s.cache, Some(&reg))?),
                namespaces: c.namespaces.clone(),
            }])
        }
        SourceKind::Galaxy => {
            let url = url()?;
            let token = match &c.token_env {
                Some(var) => Some(
                    std::env::var(var)
                        .with_context(|| format!("[[source]] {url}: token_env {var} is not set"))?,
                ),
                None => None,
            };
            let auth = match (token, &c.auth_url) {
                (token, Some(auth_url)) => galaxy::Auth::Keycloak {
                    auth_url: auth_url.clone(),
                    token,
                    client_id: "cloud-services".into(),
                    client_secret: None,
                },
                (Some(t), None) => galaxy::Auth::Token(t),
                (None, None) => galaxy::Auth::None,
            };
            let mut server = galaxy::Server {
                name: String::new(),
                url,
                auth,
                validate_certs: !c.insecure,
                timeout: std::time::Duration::from_secs(60),
            };
            server.name = c.name.clone().unwrap_or_else(|| server.host());
            Ok(vec![galaxy(s, server, c.namespaces.clone())?])
        }
    }
}

/// `--server` / `source:`: a source by name or URL; an unknown URL is a
/// Galaxy server (with the token file's token, as ansible-galaxy does).
fn pick_server<'a>(s: &Settings<'a>, list: Vec<Source<'a>>, want: &str) -> Result<Source<'a>> {
    let want_url = want.trim_end_matches('/');
    let names: Vec<String> = list.iter().map(|x| x.name.clone()).collect();
    for mut src in list {
        let url_match = match &src.kind {
            Kind::Galaxy(g) => g.url().trim_end_matches('/') == want_url,
            Kind::Registry(_) => false,
        };
        if src.name == want || url_match {
            src.namespaces.clear();
            return Ok(src);
        }
    }
    if !(want.starts_with("https://") || want.starts_with("http://")) {
        bail!(
            "no source named '{want}' (known: {}); pass a name or a Galaxy server URL",
            names.join(", ")
        );
    }
    let server = galaxy::Server {
        name: want.into(),
        url: want.into(),
        auth: s
            .ansible
            .file_token()
            .map_or(galaxy::Auth::None, galaxy::Auth::Token),
        validate_certs: true,
        timeout: std::time::Duration::from_secs(60),
    };
    galaxy(s, server, Vec::new())
}
