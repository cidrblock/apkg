//! OCI registry transport over [`oci_client`].
//!
//! apkg serializes every manifest itself and pushes the raw bytes, so the
//! digest it reports is the digest of exactly what the registry stored.
//! Referrers are pushed with a `subject`; on registries without the native
//! referrers API apkg also maintains the spec's tag-schema fallback index.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use oci_client::manifest::{ImageIndexEntry, OciDescriptor, OciImageIndex, OciImageManifest};
use sha2::{Digest, Sha256};

mod client;
pub(crate) use client::install_crypto_provider;
pub use client::{OciClient, RawManifest};

pub const MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
pub const INDEX_MEDIA_TYPE: &str = "application/vnd.oci.image.index.v1+json";
pub const EMPTY_MEDIA_TYPE: &str = "application/vnd.oci.empty.v1+json";
/// The empty JSON object the OCI image spec defines for configless artifacts.
pub const EMPTY_CONFIG: &[u8] = b"{}";

/// `sha256:<hex>` of `data`.
/// Why a registry lookup came back empty, when it is not a real failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// Unknown repository, tag or manifest (404, NAME_UNKNOWN, ...).
    NotFound,
    /// Unauthorized or denied: missing, or private to someone else. Some
    /// registries (quay.io) answer this for repositories that do not exist.
    Denied,
}

/// Classify a registry error as "not there" rather than a failure.
pub fn missing(e: &anyhow::Error) -> Option<Missing> {
    use oci_client::errors::{OciDistributionError as E, OciErrorCode as C};
    e.chain().find_map(|c| match c.downcast_ref::<E>()? {
        E::ImageManifestNotFoundError(_) => Some(Missing::NotFound),
        E::ServerError { code: 404, .. } => Some(Missing::NotFound),
        E::ServerError {
            code: 401 | 403, ..
        } => Some(Missing::Denied),
        E::AuthenticationFailure(_) => Some(Missing::Denied),
        E::RegistryError { envelope, .. } => envelope.errors.iter().find_map(|o| match o.code {
            C::NameUnknown | C::ManifestUnknown | C::NotFound | C::BlobUnknown => {
                Some(Missing::NotFound)
            }
            C::Unauthorized | C::Denied => Some(Missing::Denied),
            _ => None,
        }),
        _ => None,
    })
}

pub fn sha256_digest(data: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(data)))
}

fn descriptor(media_type: &str, data: &[u8]) -> OciDescriptor {
    OciDescriptor {
        media_type: media_type.to_owned(),
        digest: sha256_digest(data),
        size: i64::try_from(data.len()).unwrap_or(i64::MAX),
        urls: None,
        annotations: None,
        artifact_type: None,
    }
}

/// A blob with its descriptor.
#[derive(Debug, Clone)]
pub struct Blob {
    pub data: Vec<u8>,
    pub descriptor: OciDescriptor,
}

impl Blob {
    pub fn new(data: Vec<u8>, media_type: &str) -> Self {
        let descriptor = descriptor(media_type, &data);
        Self { data, descriptor }
    }

    pub fn with_annotations(mut self, annotations: BTreeMap<String, String>) -> Self {
        self.descriptor.annotations = (!annotations.is_empty()).then_some(annotations);
        self
    }

    /// The OCI empty config blob.
    pub fn empty() -> Self {
        Self::new(EMPTY_CONFIG.to_vec(), EMPTY_MEDIA_TYPE)
    }
}

/// An artifact ready to push.
#[derive(Debug, Clone)]
pub struct Artifact {
    pub artifact_type: Option<String>,
    pub config: Blob,
    pub layers: Vec<Blob>,
    pub annotations: BTreeMap<String, String>,
    pub subject: Option<OciDescriptor>,
}

impl Artifact {
    /// The image manifest and its serialized bytes.
    pub fn manifest(&self) -> Result<(OciImageManifest, Vec<u8>)> {
        let manifest = OciImageManifest {
            schema_version: 2,
            media_type: Some(MANIFEST_MEDIA_TYPE.to_owned()),
            config: self.config.descriptor.clone(),
            layers: self.layers.iter().map(|l| l.descriptor.clone()).collect(),
            subject: self.subject.clone(),
            artifact_type: self.artifact_type.clone(),
            annotations: (!self.annotations.is_empty()).then(|| self.annotations.clone()),
        };
        let bytes = serde_json::to_vec(&manifest)?;
        Ok((manifest, bytes))
    }
}

/// A pushed manifest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Pushed {
    /// `host/repo:tag`, or `host/repo@digest` when untagged.
    pub reference: String,
    pub digest: String,
    pub media_type: String,
    pub size: i64,
}

impl Pushed {
    pub fn new(host: &str, repo: &str, tag: Option<&str>, media_type: &str, bytes: &[u8]) -> Self {
        let d = descriptor(media_type, bytes);
        let reference = match tag {
            Some(t) => format!("{host}/{repo}:{t}"),
            None => format!("{host}/{repo}@{}", d.digest),
        };
        Self {
            reference,
            digest: d.digest,
            media_type: d.media_type,
            size: d.size,
        }
    }

    /// Descriptor for use as a referrer `subject`.
    pub fn descriptor(&self) -> OciDescriptor {
        OciDescriptor {
            media_type: self.media_type.clone(),
            digest: self.digest.clone(),
            size: self.size,
            urls: None,
            annotations: None,
            artifact_type: None,
        }
    }
}

/// Merge `extra` into a raw OCI image manifest's `annotations`, keeping every
/// other field. Rejects non-OCI manifests, which cannot carry annotations.
pub fn annotate_raw_manifest(raw: &[u8], extra: &BTreeMap<String, String>) -> Result<Vec<u8>> {
    let mut value: serde_json::Value =
        serde_json::from_slice(raw).context("manifest is not JSON")?;
    let obj = value.as_object_mut().context("manifest is not an object")?;
    match obj.get("mediaType").and_then(|m| m.as_str()) {
        Some(MANIFEST_MEDIA_TYPE) => {}
        Some(other) => {
            bail!("cannot annotate a '{other}' manifest; the image must be pushed in OCI format")
        }
        None if obj.contains_key("config") && obj.contains_key("layers") => {}
        None => bail!("manifest has no mediaType and is not an image manifest"),
    }
    let ann = obj
        .entry("annotations")
        .or_insert_with(|| serde_json::Value::Object(Default::default()))
        .as_object_mut()
        .context("manifest annotations is not an object")?;
    for (k, v) in extra {
        ann.insert(k.clone(), serde_json::Value::String(v.clone()));
    }
    Ok(serde_json::to_vec(&value)?)
}

/// Serialized OCI image index over per-platform image manifests, in the
/// given order. Built as JSON directly because `oci-client` models
/// architectures as a closed enum.
pub fn image_index(
    members: &[(crate::platform::Platform, Pushed)],
    annotations: &BTreeMap<String, String>,
) -> Result<Vec<u8>> {
    let manifests: Vec<serde_json::Value> = members
        .iter()
        .map(|(platform, pushed)| {
            serde_json::json!({
                "mediaType": pushed.media_type,
                "digest": pushed.digest,
                "size": pushed.size,
                "platform": platform.to_json(),
            })
        })
        .collect();
    let mut index = serde_json::json!({
        "schemaVersion": 2,
        "mediaType": INDEX_MEDIA_TYPE,
        "manifests": manifests,
    });
    if !annotations.is_empty() {
        index["annotations"] = serde_json::to_value(annotations)?;
    }
    Ok(serde_json::to_vec(&index)?)
}

/// `os`, `architecture` and `variant` from an image config blob.
pub fn config_platform(config: &[u8]) -> Result<crate::platform::Platform> {
    let v: serde_json::Value =
        serde_json::from_slice(config).context("image config is not JSON")?;
    let field = |k: &str| v.get(k).and_then(|x| x.as_str());
    let (Some(os), Some(arch)) = (field("os"), field("architecture")) else {
        bail!("image config has no os/architecture");
    };
    Ok(crate::platform::Platform::new(os, arch, field("variant")))
}

/// Tag used by the referrers tag-schema fallback for `digest`.
pub fn referrers_tag(digest: &str) -> String {
    digest.replacen(':', "-", 1)
}

/// Index entry describing a referrer manifest.
pub fn referrer_entry(artifact: &Artifact, pushed: &Pushed) -> ImageIndexEntry {
    ImageIndexEntry {
        media_type: pushed.media_type.clone(),
        digest: pushed.digest.clone(),
        size: pushed.size,
        platform: None,
        annotations: (!artifact.annotations.is_empty()).then(|| artifact.annotations.clone()),
        artifact_type: artifact
            .artifact_type
            .clone()
            .or_else(|| Some(artifact.config.descriptor.media_type.clone())),
    }
}

/// Add `entry` to a fallback referrers index, replacing any same-digest entry.
pub fn merge_referrers_index(
    existing: Option<OciImageIndex>,
    entry: ImageIndexEntry,
) -> OciImageIndex {
    let mut index = existing.unwrap_or(OciImageIndex {
        schema_version: 2,
        media_type: Some(INDEX_MEDIA_TYPE.to_owned()),
        manifests: Vec::new(),
        artifact_type: None,
        annotations: None,
    });
    index.manifests.retain(|m| m.digest != entry.digest);
    index.manifests.push(entry);
    index
}

#[cfg(test)]
mod tests;
