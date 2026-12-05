//! A Galaxy server as a collection source. Tarballs are checked against
//! the sha256 the API publishes and cached by it, like registry blobs.

use anyhow::{Context, Result, bail};
use semver::Version;

use super::Lookup;
use crate::galaxy::{Client, Server};
use crate::install::archive::Archive;
use crate::install::cache::{self, Cache};
use crate::install::resolve::Fetched;
use crate::install::version::VersionSpec;
use crate::ui;

pub struct GalaxySource<'a> {
    client: Client,
    cache: &'a Cache,
}

impl<'a> GalaxySource<'a> {
    pub fn new(server: Server, cache: &'a Cache) -> Result<Self> {
        Ok(Self {
            client: Client::new(server)?,
            cache,
        })
    }

    pub fn url(&self) -> &str {
        &self.client.server.url
    }

    pub async fn lookup(&self, ns: &str, name: &str, spec: &VersionSpec) -> Result<Lookup> {
        let host = self.client.server.host();
        let fqcn = format!("{ns}.{name}");
        let label = match spec {
            VersionSpec::Latest => fqcn.clone(),
            s => format!("{fqcn} {s}"),
        };
        // The step covers the version listing too: on Galaxy that is most
        // of an install's time, and it should show where it goes.
        let step = ui::step(format!("Resolving {label} on {host}"));
        let Some(published) = self.client.versions(ns, name).await? else {
            step.cancel();
            return Ok(Lookup::Missing(format!("not on {host}")));
        };
        let version = pick(&published, spec).with_context(|| format!("{fqcn} on {host}"))?;
        let info = self
            .client
            .version(ns, name, &version.to_string())
            .await?
            .with_context(|| format!("{fqcn} {version} is listed on {host} but has no details"))?;
        step.done_with(&version.to_string());
        let digest = format!("sha256:{}", info.artifact.sha256.to_lowercase());
        let reference = format!("{host}/{fqcn}:{version}");
        let bytes = match self.cache.get_blob(&digest)? {
            Some(b) => b,
            None => {
                let step = ui::step(format!("Downloading {reference}"));
                let b = self.client.download(&info.download_url).await?;
                cache::verify(&digest, &b)
                    .with_context(|| format!("{reference}: download does not match its sha256"))?;
                self.cache.put_blob(&digest, &b)?;
                step.done();
                b
            }
        };
        let archive =
            Archive::from_bytes(&bytes).with_context(|| format!("reading {reference}"))?;
        if archive.info.version != version.to_string() {
            bail!(
                "{reference}: the tarball says version {}",
                archive.info.version
            );
        }
        Ok(Lookup::Found(Box::new(Fetched {
            reference,
            digest: digest.clone(),
            layer_digest: digest,
            archive,
            mutable: false,
            extras: Vec::new(),
        })))
    }
}

/// The highest published version satisfying `spec`.
pub fn pick(published: &[String], spec: &VersionSpec) -> Result<Version> {
    let mut versions: Vec<Version> = published
        .iter()
        .filter_map(|v| Version::parse(v).ok())
        .collect();
    versions.sort();
    if let Some(v) = versions.iter().rev().find(|v| spec.matches(v)) {
        return Ok(v.clone());
    }
    let newest: Vec<String> = versions
        .iter()
        .rev()
        .take(10)
        .map(Version::to_string)
        .collect();
    bail!("no version matches {spec}; newest: {}", newest.join(", "))
}
