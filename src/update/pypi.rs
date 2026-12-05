//! apkg installed from PyPI (`ansible-apkg`, by pip or `uv tool`): the
//! binary belongs to pip, so apkg must not replace it. Updates go through
//! pip or uv instead.

use std::path::Path;

/// The PyPI distribution.
pub const DIST: &str = "ansible-apkg";

/// How to update a PyPI install.
pub const HOW: &str = "`uv tool upgrade ansible-apkg` or `pip install -U ansible-apkg`";

/// True when `exe` was installed by the `ansible-apkg` wheel: its
/// directory's parent (a venv, a `uv tool` env, `~/.local` or a system
/// prefix) holds `lib*/python*/site-packages/ansible_apkg-*.dist-info`
/// (or `Lib/site-packages/...` on Windows).
pub fn installed_by_pypi(exe: &Path) -> bool {
    let exe = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    let Some(prefix) = exe.parent().and_then(Path::parent) else {
        return false;
    };
    let mut sites = vec![prefix.join("Lib").join("site-packages")];
    for lib in ["lib", "lib64"] {
        for py in children(&prefix.join(lib)) {
            if name_of(&py).starts_with("python") {
                sites.push(py.join("site-packages"));
            }
        }
    }
    sites.iter().any(|site| {
        children(site).iter().any(|p| {
            let n = name_of(p);
            n.starts_with("ansible_apkg-") && n.ends_with(".dist-info")
        })
    })
}

fn children(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_dist_info_beside_the_binary() {
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("apkg"), b"").unwrap();
        assert!(!installed_by_pypi(&bin.join("apkg")));
        let site = t.path().join("lib/python3.12/site-packages");
        std::fs::create_dir_all(site.join("other-1.0.dist-info")).unwrap();
        assert!(!installed_by_pypi(&bin.join("apkg")));
        std::fs::create_dir_all(site.join("ansible_apkg-0.13.0.dist-info")).unwrap();
        assert!(installed_by_pypi(&bin.join("apkg")));
    }
}
