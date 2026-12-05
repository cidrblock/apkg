//! An OCI registry as a collection source.

use anyhow::{Context, Result, bail};

use super::Lookup;
use crate::config::{Config, Registry};
use crate::install::cache::Cache;
use crate::install::collection;
use crate::install::resolve::Fetched;
use crate::install::version::{self, VersionSpec, select_tag};
use crate::oci::{self, Missing, OciClient};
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

    pub async fn lookup(&self, namespace: &str, name: &str, spec: &VersionSpec) -> Result<Lookup> {
        let Some((client, reg)) = self.configured.as_ref().or(self.fallback.as_ref()) else {
            return Ok(Lookup::Skip);
        };
        let fqcn = format!("{namespace}.{name}");
        let repo = crate::collection::repository(self.config, namespace, name)?;
        let where_ = reg.reference(&repo, "");
        let where_ = where_.trim_end_matches(':');
        let tags = match client.list_tags(&repo).await {
            Ok(t) => t,
            Err(e) => {
                return match oci::missing(&e) {
                    Some(Missing::NotFound) => Ok(Lookup::Missing(format!("no {where_}"))),
                    Some(Missing::Denied) => Ok(Lookup::Missing(format!(
                        "access denied to {where_} (missing or private)"
                    ))),
                    None => Err(e),
                };
            }
        };
        let mut versions: Vec<_> = tags
            .iter()
            .filter_map(|t| version::tag_version(t))
            .collect();
        if versions.is_empty() {
            return Ok(Lookup::Missing(format!("no versions in {where_}")));
        }
        let label = match spec {
            VersionSpec::Latest => fqcn.clone(),
            s => format!("{fqcn} {s}"),
        };
        let step = ui::step(format!("Resolving {label}"));
        let Some((tag, _)) = select_tag(&tags, spec) else {
            versions.sort();
            let newest: Vec<String> = versions
                .iter()
                .rev()
                .take(10)
                .map(|v| v.to_string())
                .collect();
            bail!(
                "{where_} has no version matching {spec}; newest: {}",
                newest.join(", ")
            );
        };
        let manifest = client
            .pull_any_manifest(&repo, &tag)
            .await
            .with_context(|| format!("{fqcn} {tag}"))?;
        step.done_with(&tag);
        let f = collection::fetch(
            client,
            &self.config.collection,
            self.cache,
            &repo,
            reg.reference(&repo, &tag),
            &manifest,
        )
        .await?;
        Ok(Lookup::Found(Box::new(f)))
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
