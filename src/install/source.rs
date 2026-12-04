//! Where collections named by `ns.name` (and dependencies) are looked up.

use anyhow::{Context, Result};

use super::resolve::{Fetch, Fetched};
use super::version::VersionSpec;
use super::{cache::Cache, collection, resolve_tag};
use crate::config::{Config, Registry};
use crate::oci::OciClient;
use crate::ui;

/// The configured registry, or else the registry and prefix of the first
/// collection named by full reference.
pub struct RegistrySource<'a> {
    pub config: &'a Config,
    pub cache: &'a Cache,
    configured: Option<(OciClient, Registry)>,
    fallback: Option<(OciClient, Registry)>,
}

impl<'a> RegistrySource<'a> {
    pub fn new(config: &'a Config, cache: &'a Cache, registry: Option<&Registry>) -> Result<Self> {
        let configured = match registry {
            Some(r) => Some((OciClient::new(r)?, r.clone())),
            None => None,
        };
        Ok(Self {
            config,
            cache,
            configured,
            fallback: None,
        })
    }

    /// With no configured registry, dependencies of
    /// `host/prefix/<collection path>:tag` are looked up under the same
    /// `host/prefix`.
    pub fn learn_fallback(&mut self, reg: &Registry, repo: &str, f: &Fetched) -> Result<()> {
        if self.configured.is_some() || self.fallback.is_some() {
            return Ok(());
        }
        let info = &f.archive.info;
        let Ok(own) = crate::collection::repository(self.config, &info.namespace, &info.name)
        else {
            return Ok(());
        };
        let Some(prefix) = fallback_prefix(repo, &own) else {
            return Ok(());
        };
        let reg = Registry {
            host: reg.host.clone(),
            prefix,
            insecure: reg.insecure,
        };
        self.fallback = Some((OciClient::new(&reg)?, reg));
        Ok(())
    }
}

/// The prefix in front of a collection's own repository path:
/// `Some(None)` for none, `None` when `repo` does not end with `own`.
pub fn fallback_prefix(repo: &str, own: &str) -> Option<Option<String>> {
    if repo == own {
        return Some(None);
    }
    repo.strip_suffix(own)
        .and_then(|p| p.strip_suffix('/'))
        .filter(|p| !p.is_empty())
        .map(|p| Some(p.to_owned()))
}

impl Fetch for RegistrySource<'_> {
    async fn fetch(&self, namespace: &str, name: &str, spec: &VersionSpec) -> Result<Fetched> {
        let fqcn = format!("{namespace}.{name}");
        let (client, reg) = self
            .configured
            .as_ref()
            .or(self.fallback.as_ref())
            .with_context(|| {
                format!("no registry to look up {fqcn} in: pass --registry or set [registry] url")
            })?;
        let repo = crate::collection::repository(self.config, namespace, name)?;
        let label = match spec {
            VersionSpec::Latest => fqcn.clone(),
            s => format!("{fqcn} {s}"),
        };
        let step = ui::step(format!("Resolving {label}"));
        let tag = resolve_tag(client, &repo, spec).await?;
        let manifest = client.pull_any_manifest(&repo, &tag).await?;
        step.done_with(&tag);
        collection::fetch(
            client,
            &self.config.collection,
            self.cache,
            &repo,
            reg.reference(&repo, &tag),
            &manifest,
        )
        .await
    }
}
