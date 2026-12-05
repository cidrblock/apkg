//! Collection tarballs named directly: a file on disk or an `http(s)` URL
//! (`type: file` / `type: url` in requirements.yml). Neither has a
//! published digest; the report shows the digest of what was used.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::archive::Archive;
use super::cache::Cache;
use super::resolve::Fetched;
use crate::ui;

fn fetched(reference: String, bytes: &[u8]) -> Result<Fetched> {
    let digest = crate::oci::sha256_digest(bytes);
    let archive = Archive::from_bytes(bytes)
        .with_context(|| format!("{reference} is not a collection tarball"))?;
    Ok(Fetched {
        reference,
        digest: digest.clone(),
        layer_digest: digest,
        archive,
        mutable: true,
        extras: Vec::new(),
    })
}

pub fn from_file(path: &Path) -> Result<Fetched> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    fetched(path.display().to_string(), &bytes)
}

pub async fn from_url(url: &str, cache: &Cache) -> Result<Fetched> {
    crate::oci::install_crypto_provider();
    let http = reqwest::Client::builder()
        .user_agent(concat!("apkg/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()?;
    let step = ui::step(format!("Downloading {url}"));
    let resp = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("downloading {url}"))?;
    if !resp.status().is_success() {
        bail!("downloading {url}: {}", resp.status());
    }
    let bytes = resp
        .bytes()
        .await
        .with_context(|| format!("downloading {url}"))?;
    step.done();
    let f = fetched(url.to_owned(), &bytes)?;
    cache.put_blob(&f.digest, &bytes)?;
    Ok(f)
}
