//! Content-addressed local cache:
//!
//! ```text
//! <cache>/blobs/sha256/<hex>          collection tarballs, verified on read
//! <cache>/wheels/<hex>/<name>.whl     wheels synthesized from blob <hex>
//! ```
//!
//! `<cache>` is `$APKG_CACHE_DIR`, else `$XDG_CACHE_HOME/apkg`, else
//! `~/.cache/apkg`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::oci::sha256_digest;

pub const ENV_CACHE_DIR: &str = "APKG_CACHE_DIR";

#[derive(Debug, Clone)]
pub struct Cache {
    pub root: PathBuf,
}

impl Cache {
    /// The cache directory from the environment.
    pub fn from_env() -> Result<Self> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let root = var(ENV_CACHE_DIR)
            .or_else(|| var("XDG_CACHE_HOME").map(|d| d.join("apkg")))
            .or_else(|| var("HOME").map(|h| h.join(".cache/apkg")))
            .context("cannot find a cache directory: set APKG_CACHE_DIR or HOME")?;
        Ok(Self { root })
    }

    fn hex(digest: &str) -> Result<&str> {
        match digest.strip_prefix("sha256:") {
            Some(h) if h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(h),
            _ => bail!("unsupported digest '{digest}' (apkg verifies sha256 only)"),
        }
    }

    pub fn blob_path(&self, digest: &str) -> Result<PathBuf> {
        Ok(self.root.join("blobs/sha256").join(Self::hex(digest)?))
    }

    pub fn wheel_path(&self, digest: &str, file_name: &str) -> Result<PathBuf> {
        Ok(self
            .root
            .join("wheels")
            .join(Self::hex(digest)?)
            .join(file_name))
    }

    /// A cached blob, if present and its content still matches `digest`.
    /// A corrupt entry is removed.
    pub fn get_blob(&self, digest: &str) -> Result<Option<Vec<u8>>> {
        let path = self.blob_path(digest)?;
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(None);
        };
        if sha256_digest(&bytes) == digest {
            return Ok(Some(bytes));
        }
        tracing::warn!("cached blob {} is corrupt; fetching again", path.display());
        let _ = std::fs::remove_file(&path);
        Ok(None)
    }

    /// Store a blob after checking it matches `digest`.
    pub fn put_blob(&self, digest: &str, bytes: &[u8]) -> Result<PathBuf> {
        verify(digest, bytes)?;
        let path = self.blob_path(digest)?;
        write_atomic(&path, bytes)?;
        Ok(path)
    }
}

/// Fail unless `bytes` hash to `digest`.
pub fn verify(digest: &str, bytes: &[u8]) -> Result<()> {
    let actual = sha256_digest(bytes);
    if actual != digest {
        bail!("digest mismatch: registry said {digest}, content is {actual}");
    }
    Ok(())
}

/// Write via a temporary file in the same directory, then rename, so a
/// reader never sees a partial file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("cache path has no parent")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut tmp, bytes)?;
    tmp.persist(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}
