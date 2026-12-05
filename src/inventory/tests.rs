use super::fixture::{self, manifest, write};
use super::read::record_path;
use super::*;

#[test]
fn venv_scan_finds_every_kind() {
    let t = tempfile::tempdir().unwrap();
    let (venv, checkout) = fixture::venv(t.path());
    let inv = Inventory::scan(Location::Venv(venv)).unwrap();
    assert_eq!(inv.ansible_core.as_deref(), Some("2.19.4"));
    let got: Vec<(&str, Option<&str>, Kind)> = inv
        .collections
        .iter()
        .map(|c| (c.fqcn.as_str(), c.version.as_deref(), c.kind))
        .collect();
    assert_eq!(
        got,
        [
            ("acme.demo", Some("1.0.0"), Kind::Wheel),
            ("ansible.utils", Some("1.5.0"), Kind::Unmanaged),
            ("my.col", Some("0.1.0"), Kind::Editable),
        ]
    );
    let demo = inv.get("acme.demo").unwrap();
    assert_eq!(
        demo.distribution.as_deref(),
        Some("ansible-collection-acme-demo")
    );
    assert_eq!(demo.source.as_deref(), Some("galaxy/acme.demo:1.0.0"));
    assert_eq!(demo.requires_ansible.as_deref(), Some(">=2.15.0"));
    assert_eq!(demo.dependencies["ansible.utils"], ">=2.0.0");
    let col = inv.get("my.col").unwrap();
    assert_eq!(col.path, checkout.join("ansible_collections/my/col"));
    assert_eq!(col.dependencies["acme.demo"], ">=1.0.0");
    assert_eq!(inv.warnings.len(), 1, "{:?}", inv.warnings);
    assert!(inv.warnings[0].contains("ansible-collection-gone-x"));
    let users: Vec<&str> = inv
        .dependents("acme.demo")
        .iter()
        .map(|c| c.fqcn.as_str())
        .collect();
    assert_eq!(users, ["my.col"]);
}

#[test]
fn venv_scan_errors() {
    let t = tempfile::tempdir().unwrap();
    let e = Inventory::scan(Location::Venv(t.path().join("nope"))).unwrap_err();
    assert!(e.to_string().contains("does not exist"), "{e}");
    let e = Inventory::scan(Location::Venv(t.path().to_path_buf())).unwrap_err();
    assert!(e.to_string().contains("not a virtualenv"), "{e}");
}

#[cfg(unix)]
#[test]
fn collections_path_scan_marks_links() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("cols");
    write(
        &dir.join("ansible_collections/a/b/MANIFEST.json"),
        &manifest("2.0.0", ""),
    );
    let checkout = t.path().join("src");
    write(&checkout.join("galaxy.yml"), "version: 0.3.0\n");
    std::fs::create_dir_all(dir.join("ansible_collections/c")).unwrap();
    std::os::unix::fs::symlink(&checkout, dir.join("ansible_collections/c/d")).unwrap();
    for loc in [dir.clone(), dir.join("ansible_collections")] {
        let inv = Inventory::scan(Location::CollectionsPath(loc)).unwrap();
        let got: Vec<(&str, Kind)> = inv
            .collections
            .iter()
            .map(|c| (c.fqcn.as_str(), c.kind))
            .collect();
        assert_eq!(got, [("a.b", Kind::Directory), ("c.d", Kind::Link)]);
    }
}

#[test]
fn bad_manifest_is_a_warning() {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join("ansible_collections/a/b/MANIFEST.json"),
        "{nope",
    );
    let inv = Inventory::scan(Location::CollectionsPath(t.path().into())).unwrap();
    assert_eq!(inv.collections[0].version, None);
    assert!(
        inv.warnings[0].starts_with("a.b: MANIFEST.json"),
        "{:?}",
        inv.warnings
    );
}

#[test]
fn record_paths() {
    assert_eq!(record_path("a/b.py,sha256=x,1").as_deref(), Some("a/b.py"));
    assert_eq!(
        record_path(r#""a,""b"".py",sha256=x,1"#).as_deref(),
        Some(r#"a,"b".py"#)
    );
    assert_eq!(record_path(""), None);
}
