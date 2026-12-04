//! Staging the collection source outside the walk of `ansible-galaxy`.
//!
//! `ansible-galaxy collection build` packs every file under the collection
//! root that is not ignored, which would include `.apkg-out` (earlier
//! tarballs, `catalog.json`). Building from a copy in `.apkg-out/src` that
//! omits the build directory avoids that without editing `galaxy.yml`.

use std::path::Path;

use anyhow::{Context, Result};

use crate::workspace::{self, OUT_DIR};

/// Staging directory name inside the build directory.
pub const STAGE_DIR: &str = "src";

/// Top-level entries never copied into the stage.
const SKIP: &[&str] = &[OUT_DIR, ".git"];

/// Copy `src` into a fresh `dst`, skipping the build directory and `.git`
/// and preserving symlinks.
pub fn stage(src: &Path, dst: &Path) -> Result<()> {
    workspace::remove_dir_if_exists(dst)?;
    copy_tree(src, dst, true)
}

fn copy_tree(src: &Path, dst: &Path, top: bool) -> Result<()> {
    std::fs::create_dir_all(dst).with_context(|| format!("creating {}", dst.display()))?;
    for entry in std::fs::read_dir(src).with_context(|| format!("reading {}", src.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        if top && SKIP.iter().any(|s| name == *s) {
            continue;
        }
        let (from, to) = (entry.path(), dst.join(&name));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            copy_symlink(&from, &to)?;
        } else if kind.is_dir() {
            copy_tree(&from, &to, false)?;
        } else {
            std::fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(from)?, to)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        copy_tree(from, to, false)
    } else {
        std::fs::copy(from, to)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_build_dir_and_git() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["plugins/modules", ".git", OUT_DIR] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("galaxy.yml"), "x").unwrap();
        std::fs::write(root.join("plugins/modules/m.py"), "x").unwrap();
        std::fs::write(root.join(".git/HEAD"), "x").unwrap();
        std::fs::write(root.join(OUT_DIR).join("catalog.json"), "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("modules/m.py", root.join("plugins/link.py")).unwrap();

        let dst = root.join(OUT_DIR).join("src");
        stage(root, &dst).unwrap();
        assert!(dst.join("galaxy.yml").is_file());
        assert!(dst.join("plugins/modules/m.py").is_file());
        assert!(!dst.join(".git").exists());
        assert!(!dst.join(OUT_DIR).exists());
        #[cfg(unix)]
        assert!(
            dst.join("plugins/link.py")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );

        // Re-staging replaces the previous stage.
        std::fs::write(dst.join("stale"), "x").unwrap();
        stage(root, &dst).unwrap();
        assert!(!dst.join("stale").exists());
    }
}
