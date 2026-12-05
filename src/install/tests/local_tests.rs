use std::path::{Path, PathBuf};

use crate::install::archive::Archive;
use crate::install::extract::Outcome;
use crate::install::local::{self, collection_root};
use crate::install::pyreqs;

fn checkout(parent: &Path, rel: &str) -> PathBuf {
    let dir = parent.join(rel);
    std::fs::create_dir_all(dir.join("meta")).unwrap();
    std::fs::write(
        dir.join("galaxy.yml"),
        "namespace: acme\nname: demo\nversion: 1.2.0\nreadme: README.md\nauthors: [A]\n\
         dependencies:\n  acme.base: '>=1.0.0'\nbuild_ignore: ['.tox']\n",
    )
    .unwrap();
    std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
    std::fs::write(
        dir.join("requirements.txt"),
        "-r requirements/extra.txt\njmespath\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("requirements")).unwrap();
    std::fs::write(dir.join("requirements/extra.txt"), "netaddr>=0.8\n").unwrap();
    std::fs::write(dir.join("meta/runtime.yml"), "requires_ansible: '>=2.15'\n").unwrap();
    dir.canonicalize().unwrap()
}

#[test]
fn reads_a_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = checkout(tmp.path(), "src/demo");
    let f = local::fetched(&dir, &[]).unwrap();
    assert_eq!(f.archive.fqcn(), "acme.demo");
    assert_eq!(f.archive.info.version, "1.2.0");
    assert_eq!(f.archive.info.dependencies["acme.base"], ">=1.0.0");
    assert_eq!(f.reference, dir.display().to_string());
    assert!(f.archive.files.is_empty(), "nothing is read into memory");

    let py = pyreqs::extract(&f.archive);
    assert_eq!(py.source.as_deref(), Some("requirements.txt"));
    assert_eq!(py.requires, ["netaddr>=0.8", "jmespath"]);
    assert_eq!(f.archive.text("../etc/passwd"), None);

    std::fs::write(dir.join("galaxy.yml"), "name: demo\n").unwrap();
    let err = format!("{:#}", Archive::from_dir(&dir).unwrap_err());
    assert!(err.contains("are required"), "{err}");
    let err = format!("{:#}", Archive::from_dir(tmp.path()).unwrap_err());
    assert!(err.contains("no galaxy.yml"), "{err}");
}

#[test]
fn collection_roots() {
    let p = Path::new("/w/ansible_collections/acme/demo");
    assert_eq!(
        collection_root(p, "acme", "demo"),
        Some(PathBuf::from("/w"))
    );
    assert_eq!(collection_root(p, "acme", "other"), None);
    assert_eq!(
        collection_root(Path::new("/w/collections/acme/demo"), "acme", "demo"),
        None
    );
    assert_eq!(collection_root(Path::new("/demo"), "acme", "demo"), None);
}

#[test]
fn path_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let venv = tmp.path().join("venv");

    let laid_out = checkout(tmp.path(), "work/ansible_collections/acme/demo");
    assert_eq!(
        local::path_entry(&laid_out, "acme", "demo", &venv).unwrap(),
        tmp.path().canonicalize().unwrap().join("work")
    );
    assert!(!venv.exists(), "no link tree needed");

    let plain = checkout(tmp.path(), "src/demo");
    let entry = local::path_entry(&plain, "acme", "demo", &venv).unwrap();
    assert_eq!(entry, venv.join("apkg-editable/acme.demo"));
    let link = entry.join("ansible_collections/acme/demo");
    assert_eq!(std::fs::read_link(&link).unwrap(), plain);
    assert!(link.join("galaxy.yml").is_file());
    // Idempotent.
    local::path_entry(&plain, "acme", "demo", &venv).unwrap();
}

#[test]
fn links_into_collections_path() {
    let tmp = tempfile::tempdir().unwrap();
    let a = checkout(tmp.path(), "a/demo");
    let b = checkout(tmp.path(), "b/demo");
    let dest = tmp.path().join("cols/ansible_collections/acme/demo");

    assert_eq!(local::link(&a, &dest, false).unwrap(), Outcome::Installed);
    assert_eq!(local::link(&a, &dest, false).unwrap(), Outcome::Unchanged);
    match local::link(&b, &dest, false).unwrap() {
        Outcome::Replaced(old) => assert!(old.contains("a/demo"), "{old}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_link(&dest).unwrap(), b);

    // A real copy is replaced only with --force.
    std::fs::remove_file(&dest).unwrap();
    std::fs::create_dir_all(dest.join("plugins")).unwrap();
    let err = local::link(&a, &dest, false).unwrap_err().to_string();
    assert!(err.contains("--force"), "{err}");
    assert!(dest.join("plugins").is_dir());
    assert!(matches!(
        local::link(&a, &dest, true).unwrap(),
        Outcome::Replaced(_)
    ));
    assert_eq!(std::fs::read_link(&dest).unwrap(), a);
}
