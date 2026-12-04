//! Network operations against one registry.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use oci_client::client::{ClientConfig, ClientProtocol};
use oci_client::manifest::{OciDescriptor, OciImageIndex};
use oci_client::secrets::RegistryAuth;
use oci_client::{Client, Reference, RegistryOperation};

use super::{
    Artifact, Blob, INDEX_MEDIA_TYPE, MANIFEST_MEDIA_TYPE, Pushed, annotate_raw_manifest,
    merge_referrers_index, referrer_entry, referrers_tag, sha256_digest,
};
use crate::auth::{self, AuthSource};
use crate::config::Registry;

/// rustls needs a process-wide crypto provider; apkg uses ring. Installing
/// twice is harmless (the second call returns an error we ignore).
///
/// rustls 0.23.48 deprecates the ring provider for lacking post-quantum key
/// exchange. apkg keeps ring deliberately: it builds for static musl and
/// macOS targets without cmake/clang, and registry traffic does not need
/// PQ key exchange. Revisit when moving to aws-lc-rs.
#[allow(deprecated)]
fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Registry client bound to one registry and its credentials.
pub struct OciClient {
    client: Client,
    auth: RegistryAuth,
    pub registry: Registry,
    pub auth_source: AuthSource,
}

impl OciClient {
    pub fn new(registry: &Registry) -> Result<Self> {
        install_crypto_provider();
        let creds = auth::resolve(&registry.host)?;
        tracing::debug!("credentials for {}: {}", registry.host, creds.source);
        let config = ClientConfig {
            protocol: if registry.insecure {
                ClientProtocol::Http
            } else {
                ClientProtocol::Https
            },
            ..Default::default()
        };
        Ok(Self {
            client: Client::new(config),
            auth: creds.auth,
            registry: registry.clone(),
            auth_source: creds.source,
        })
    }

    fn reference(&self, repo: &str, tag: Option<&str>, digest: Option<&str>) -> Reference {
        let host = self.registry.host.clone();
        let repo = self.registry.repository(repo);
        match (tag, digest) {
            (Some(t), _) => Reference::with_tag(host, repo, t.to_owned()),
            (None, Some(d)) => Reference::with_digest(host, repo, d.to_owned()),
            (None, None) => Reference::with_tag(host, repo, "latest".into()),
        }
    }

    async fn authenticate(&self, r: &Reference, op: RegistryOperation) -> Result<()> {
        self.client.auth(r, &self.auth, op).await.with_context(|| {
            format!(
                "authenticating to {} ({})",
                self.registry.host, self.auth_source
            )
        })?;
        Ok(())
    }

    /// Check that the registry is reachable and the credentials are accepted
    /// for pulling `repo`.
    pub async fn check(&self, repo: &str) -> Result<()> {
        let r = self.reference(repo, Some("latest"), None);
        self.authenticate(&r, RegistryOperation::Pull).await
    }

    async fn push_blob(&self, r: &Reference, blob: &Blob) -> Result<()> {
        let digest = &blob.descriptor.digest;
        if self.client.blob_exists(r, digest).await.unwrap_or(false) {
            tracing::debug!("blob {digest} already present");
            return Ok(());
        }
        self.client
            .push_blob(r, blob.data.clone(), digest)
            .await
            .with_context(|| format!("pushing blob {digest}"))?;
        Ok(())
    }

    async fn push_raw(&self, r: &Reference, bytes: Vec<u8>, media_type: &str) -> Result<()> {
        self.client
            .push_manifest_raw(r, bytes, media_type.parse()?)
            .await
            .with_context(|| format!("pushing manifest to {r}"))?;
        Ok(())
    }

    /// Push `artifact` to `repo`, tagged with `tag` or untagged (by digest).
    pub async fn push_artifact(
        &self,
        repo: &str,
        tag: Option<&str>,
        artifact: &Artifact,
    ) -> Result<Pushed> {
        let (_, bytes) = artifact.manifest()?;
        let digest = sha256_digest(&bytes);
        let r = self.reference(repo, tag, Some(&digest));
        self.authenticate(&r, RegistryOperation::Push).await?;
        self.push_blob(&r, &artifact.config).await?;
        for layer in &artifact.layers {
            self.push_blob(&r, layer).await?;
        }
        let pushed = Pushed::new(
            &self.registry.host,
            &self.registry.repository(repo),
            tag,
            MANIFEST_MEDIA_TYPE,
            &bytes,
        );
        self.push_raw(&r, bytes, MANIFEST_MEDIA_TYPE).await?;
        if let Some(subject) = &artifact.subject {
            self.ensure_referrer(repo, subject, artifact, &pushed)
                .await?;
        }
        Ok(pushed)
    }

    /// Push serialized manifest `bytes` of `media_type` under `tag`.
    pub async fn push_manifest(
        &self,
        repo: &str,
        tag: &str,
        bytes: Vec<u8>,
        media_type: &str,
    ) -> Result<Pushed> {
        let r = self.reference(repo, Some(tag), None);
        self.authenticate(&r, RegistryOperation::Push).await?;
        let pushed = Pushed::new(
            &self.registry.host,
            &self.registry.repository(repo),
            Some(tag),
            media_type,
            &bytes,
        );
        self.push_raw(&r, bytes, media_type).await?;
        Ok(pushed)
    }

    /// Bytes of the blob `digest` in `repo`.
    pub async fn pull_blob(&self, repo: &str, digest: &str) -> Result<Vec<u8>> {
        let r = self.reference(repo, None, Some(digest));
        self.authenticate(&r, RegistryOperation::Pull).await?;
        let mut out = Vec::new();
        self.client
            .pull_blob(&r, digest, &mut out)
            .await
            .with_context(|| format!("pulling blob {digest}"))?;
        Ok(out)
    }

    /// Raw image manifest bytes for `repo@digest`.
    pub async fn pull_manifest_by_digest(&self, repo: &str, digest: &str) -> Result<Vec<u8>> {
        let r = self.reference(repo, None, Some(digest));
        let (bytes, _) = self
            .client
            .pull_manifest_raw(&r, &self.auth, &[MANIFEST_MEDIA_TYPE])
            .await
            .with_context(|| format!("pulling manifest {r}"))?;
        Ok(bytes.to_vec())
    }

    /// Referrers of `digest` with `artifact_type`, via the referrers API or,
    /// when that lists nothing, the tag-schema fallback index.
    pub async fn discover(
        &self,
        repo: &str,
        digest: &str,
        artifact_type: &str,
    ) -> Result<Vec<oci_client::manifest::ImageIndexEntry>> {
        let matches = |i: OciImageIndex| -> Vec<oci_client::manifest::ImageIndexEntry> {
            i.manifests
                .into_iter()
                .filter(|m| m.artifact_type.as_deref() == Some(artifact_type))
                .collect()
        };
        if let Ok(index) = self.referrers(repo, digest, Some(artifact_type)).await {
            let found = matches(index);
            if !found.is_empty() {
                return Ok(found);
            }
        }
        match self.pull_index(repo, &referrers_tag(digest)).await {
            Ok(index) => Ok(matches(index)),
            Err(e) => {
                tracing::debug!("no referrers for {digest}: {e:#}");
                Ok(Vec::new())
            }
        }
    }

    /// Raw manifest bytes for `repo:tag`.
    pub async fn pull_manifest_raw(&self, repo: &str, tag: &str) -> Result<Vec<u8>> {
        let r = self.reference(repo, Some(tag), None);
        let (bytes, _) = self
            .client
            .pull_manifest_raw(&r, &self.auth, &[MANIFEST_MEDIA_TYPE])
            .await
            .with_context(|| format!("pulling manifest {r}"))?;
        Ok(bytes.to_vec())
    }

    /// Add annotations to the image manifest at `repo:tag` and re-push it
    /// under the same tag. Layers and config are unchanged; the manifest
    /// digest changes.
    pub async fn annotate(
        &self,
        repo: &str,
        tag: &str,
        annotations: &BTreeMap<String, String>,
    ) -> Result<Pushed> {
        let raw = self.pull_manifest_raw(repo, tag).await?;
        let bytes = annotate_raw_manifest(&raw, annotations)?;
        let r = self.reference(repo, Some(tag), None);
        self.authenticate(&r, RegistryOperation::Push).await?;
        let pushed = Pushed::new(
            &self.registry.host,
            &self.registry.repository(repo),
            Some(tag),
            MANIFEST_MEDIA_TYPE,
            &bytes,
        );
        self.push_raw(&r, bytes, MANIFEST_MEDIA_TYPE).await?;
        Ok(pushed)
    }

    /// Referrers of `digest` in `repo`, filtered by artifact type.
    pub async fn referrers(
        &self,
        repo: &str,
        digest: &str,
        artifact_type: Option<&str>,
    ) -> Result<OciImageIndex> {
        let r = self.reference(repo, None, Some(digest));
        self.authenticate(&r, RegistryOperation::Pull).await?;
        Ok(self.client.pull_referrers(&r, artifact_type).await?)
    }

    /// Make the referrer discoverable. Registries with the referrers API
    /// index it on push; otherwise update the tag-schema fallback index.
    async fn ensure_referrer(
        &self,
        repo: &str,
        subject: &OciDescriptor,
        artifact: &Artifact,
        pushed: &Pushed,
    ) -> Result<()> {
        let listed = self
            .referrers(repo, &subject.digest, None)
            .await
            .map(|i| i.manifests.iter().any(|m| m.digest == pushed.digest))
            .unwrap_or(false);
        if listed {
            return Ok(());
        }
        tracing::debug!("registry has no referrers API; updating fallback tag index");
        let tag = referrers_tag(&subject.digest);
        let existing = match self.pull_index(repo, &tag).await {
            Ok(index) => Some(index),
            Err(e) => {
                tracing::debug!("no existing referrers index: {e:#}");
                None
            }
        };
        let index = merge_referrers_index(existing, referrer_entry(artifact, pushed));
        let r = self.reference(repo, Some(&tag), None);
        self.push_raw(&r, serde_json::to_vec(&index)?, INDEX_MEDIA_TYPE)
            .await
    }

    /// An image index stored under the given tag.
    pub async fn pull_index(&self, repo: &str, tag: &str) -> Result<OciImageIndex> {
        let r = self.reference(repo, Some(tag), None);
        let (bytes, _) = self
            .client
            .pull_manifest_raw(&r, &self.auth, &[INDEX_MEDIA_TYPE])
            .await?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}
