//! GitHub release metadata and release archives.

use std::io::Read;

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The parts of a GitHub release apkg uses.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

impl Release {
    /// The version from a `v1.2.3` or `1.2.3` tag.
    pub fn version(&self) -> Result<Version> {
        let raw = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        Version::parse(raw)
            .with_context(|| format!("release tag {} is not a version", self.tag_name))
    }

    /// The archive and checksum assets for `target`: its own build, or for
    /// a `*-linux-gnu` binary (built from source) the static musl build of
    /// the same architecture, which runs on any Linux. Returns the target
    /// whose build was picked.
    pub fn assets_for<'a>(&'a self, target: &'a str) -> Result<(&'a Asset, &'a Asset, String)> {
        let musl = target
            .strip_suffix("-linux-gnu")
            .map(|arch| format!("{arch}-linux-musl"));
        if let Some(musl) = musl {
            if self.find_build(target).is_none() && self.find_build(&musl).is_some() {
                let (a, c) = self.build_for(&musl)?;
                return Ok((a, c, musl));
            }
        }
        let (a, c) = self.build_for(target)?;
        Ok((a, c, target.to_owned()))
    }

    fn find_build(&self, target: &str) -> Option<&Asset> {
        let archive = format!("{}.tar.gz", archive_stem(&self.version().ok()?, target));
        self.assets.iter().find(|a| a.name == archive)
    }

    fn build_for(&self, target: &str) -> Result<(&Asset, &Asset)> {
        let archive = format!("{}.tar.gz", archive_stem(&self.version()?, target));
        let checksum = format!("{archive}.sha256");
        let find = |name: &str| self.assets.iter().find(|a| a.name == name);
        match (find(&archive), find(&checksum)) {
            (Some(a), Some(c)) => Ok((a, c)),
            (None, _) => bail!(
                "release {} has no build for {target} (no {archive})",
                self.tag_name
            ),
            (Some(_), None) => bail!(
                "release {} has no checksum for {archive}; not installing it",
                self.tag_name
            ),
        }
    }
}

/// `apkg-<version>-<target>`: archive name and its top directory.
pub fn archive_stem(version: &Version, target: &str) -> String {
    format!("apkg-{version}-{target}")
}

/// The digest from a `.sha256` file: `shasum -a 256` output or a bare digest.
pub fn parse_checksum(text: &str) -> Result<String> {
    let digest = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("checksum file does not start with a SHA-256 digest");
    }
    Ok(digest)
}

/// Fail unless `data` hashes to `expected` (lowercase hex).
pub fn verify(data: &[u8], expected: &str) -> Result<()> {
    let actual = hex::encode(Sha256::digest(data));
    if actual != expected {
        bail!("download does not match its checksum (expected {expected}, got {actual})");
    }
    Ok(())
}

/// The `apkg` binary from a release archive: `<stem>/apkg`, or `apkg` at
/// the top level.
pub fn extract_binary(archive: &[u8], stem: &str) -> Result<Vec<u8>> {
    let name = if cfg!(windows) { "apkg.exe" } else { "apkg" };
    let wanted = [format!("{stem}/{name}"), name.to_owned()];
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries().context("reading release archive")? {
        let mut entry = entry.context("reading release archive")?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?.to_string_lossy().into_owned();
        if wanted.iter().any(|w| path.trim_start_matches("./") == w) {
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            return Ok(data);
        }
    }
    bail!("release archive has no {}", wanted[0])
}
