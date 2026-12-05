use std::path::Path;

use crate::install::venv::Installer;
use crate::inventory::fixture::{self, manifest, write};
use crate::inventory::{Inventory, Kind, Location};

use super::*;

fn venv_inv(root: &Path) -> Inventory {
    let (venv, _) = fixture::venv(root);
    Inventory::scan(Location::Venv(venv)).unwrap()
}

#[test]
fn check_reports_missing_and_out_of_range() {
    let t = tempfile::tempdir().unwrap();
    let mut inv = venv_inv(t.path());
    let r = check::collections(&inv, &[]);
    let msgs: Vec<String> = r
        .problems
        .iter()
        .map(|p| format!("{} {}", p.collection.as_deref().unwrap(), p.message))
        .collect();
    assert_eq!(
        msgs,
        [
            "acme.demo needs ansible.netcommon *, which is not installed",
            "acme.demo needs ansible.utils >=2.0.0, but 1.5.0 is installed",
        ]
    );
    assert!(r.failed());
    assert_eq!(r.checked, 3);

    inv.ansible_core = Some("2.14.0".into());
    let r = check::collections(&inv, &[]);
    assert!(
        r.problems
            .iter()
            .any(|p| p.message == "requires ansible-core >=2.15.0, but 2.14.0 is installed")
    );
    inv.ansible_core = None;
    let r = check::collections(&inv, &[]);
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("not installed in this virtualenv"))
    );
}

#[test]
fn check_uses_the_shadowing_version() {
    let t = tempfile::tempdir().unwrap();
    let inv = venv_inv(t.path());
    let shadow = crate::isolation::Shadow {
        fqcn: "ansible.utils".into(),
        path: "/home/u/.ansible/collections/ansible_collections/ansible/utils".into(),
        version: Some("3.0.0".into()),
        installed: Some("1.5.0".into()),
    };
    let r = check::collections(&inv, std::slice::from_ref(&shadow));
    assert!(
        !r.problems
            .iter()
            .any(|p| p.message.contains("ansible.utils")),
        "{r:?}"
    );
    let old = crate::isolation::Shadow {
        version: Some("0.1.0".into()),
        ..shadow
    };
    let r = check::collections(&inv, &[old]);
    assert!(r.problems.iter().any(|p| p.message
        == "needs ansible.utils >=2.0.0, but ansible-core loads 0.1.0 from /home/u/.ansible/collections/ansible_collections/ansible/utils"), "{r:?}");
}

#[test]
fn python_check_output() {
    let uv = "Using Python 3.12.4 environment at: .venv\nChecked 9 packages in 2ms\nFound 1 incompatibility\nThe package `a` requires `b>=2`, but `1.0` is installed\n";
    assert_eq!(
        check::python_problems(uv),
        ["The package `a` requires `b>=2`, but `1.0` is installed"]
    );
    let pip = "a 1.0 has requirement b>=2, but you have b 1.0.\n";
    assert_eq!(
        check::python_problems(pip),
        ["a 1.0 has requirement b>=2, but you have b 1.0."]
    );
}

#[test]
fn tree_from_tops_and_marks() {
    let t = tempfile::tempdir().unwrap();
    let inv = venv_inv(t.path());
    let r = tree::report(&inv, &[]).unwrap();
    // my.col is the only collection nothing depends on.
    assert_eq!(r.roots.len(), 1);
    let col = &r.roots[0];
    assert_eq!(col.fqcn, "my.col");
    let demo = &col.dependencies[0];
    assert_eq!(
        (demo.fqcn.as_str(), demo.wanted.as_deref()),
        ("acme.demo", Some(">=1.0.0"))
    );
    let names: Vec<(&str, bool, bool)> = demo
        .dependencies
        .iter()
        .map(|d| (d.fqcn.as_str(), d.missing, d.mismatch))
        .collect();
    assert_eq!(
        names,
        [
            ("ansible.netcommon", true, false),
            ("ansible.utils", false, true)
        ]
    );
    console::set_colors_enabled(false);
    let text = r.to_string();
    assert!(text.contains("└── acme.demo 1.0.0 (>=1.0.0)"), "{text}");
    assert!(text.contains("    ├── ansible.netcommon missing"), "{text}");
    assert!(
        text.contains("    └── ansible.utils 1.5.0 (>=2.0.0) out of range"),
        "{text}"
    );

    let e = tree::report(&inv, &["no.such".into()]).unwrap_err();
    assert!(e.to_string().contains("not installed"), "{e}");
}

#[test]
fn tree_survives_cycles() {
    let t = tempfile::tempdir().unwrap();
    let ac = t.path().join("ansible_collections");
    write(
        &ac.join("a/a/MANIFEST.json"),
        &manifest("1.0.0", r#""b.b": "*""#),
    );
    write(
        &ac.join("b/b/MANIFEST.json"),
        &manifest("1.0.0", r#""a.a": "*""#),
    );
    let inv = Inventory::scan(Location::CollectionsPath(t.path().into())).unwrap();
    let r = tree::report(&inv, &[]).unwrap();
    assert_eq!(r.roots.len(), 2);
    assert!(r.roots[0].dependencies[0].dependencies[0].repeated);
}

#[test]
fn uninstall_refuses_needed_collections() {
    let t = tempfile::tempdir().unwrap();
    let inv = venv_inv(t.path());
    let e = uninstall::plan(&inv, &["ansible.utils".into()], false).unwrap_err();
    assert_eq!(
        e.to_string(),
        "ansible.utils is needed by acme.demo; uninstall those too, or pass --force"
    );
    let (picked, broken) = uninstall::plan(&inv, &["ansible.utils".into()], true).unwrap();
    assert_eq!((picked.len(), broken), (1, vec!["acme.demo".to_owned()]));
    let both = ["acme.demo".to_owned(), "my.col".to_owned()];
    let (picked, broken) = uninstall::plan(&inv, &both, false).unwrap();
    assert_eq!((picked.len(), broken.len()), (2, 0));
    let e = uninstall::plan(&inv, &["no.such".into()], false).unwrap_err();
    assert!(
        e.to_string().starts_with("no.such is not installed in"),
        "{e}"
    );
}

#[test]
fn uninstall_command_lines() {
    let py = Path::new("/v/bin/python");
    let dists = ["ansible-collection-a-b".to_owned()];
    let uv = uninstall::command(&Installer::Uv("/u/uv".into()), py, &dists).display();
    assert_eq!(
        uv,
        "/u/uv pip uninstall --python /v/bin/python ansible-collection-a-b"
    );
    let pip = uninstall::command(&Installer::Pip, py, &dists).display();
    assert_eq!(
        pip,
        "/v/bin/python -m pip uninstall -y ansible-collection-a-b"
    );
}

#[cfg(unix)]
#[test]
fn uninstall_from_collections_path_keeps_checkouts() {
    let t = tempfile::tempdir().unwrap();
    let ac = t.path().join("cols/ansible_collections");
    write(&ac.join("a/b/MANIFEST.json"), &manifest("1.0.0", ""));
    write(&ac.join("a/keep/MANIFEST.json"), &manifest("1.0.0", ""));
    let checkout = t.path().join("src");
    write(&checkout.join("galaxy.yml"), "version: 0.1.0\n");
    std::fs::create_dir_all(ac.join("c")).unwrap();
    std::os::unix::fs::symlink(&checkout, ac.join("c/d")).unwrap();
    let inv = Inventory::scan(Location::CollectionsPath(t.path().join("cols"))).unwrap();
    let names = ["a.b".to_owned(), "c.d".to_owned()];

    let dry = uninstall::run(&inv, &names, false, true, &Installer::Pip).unwrap();
    assert!(dry.dry_run && ac.join("a/b").exists());

    let r = uninstall::run(&inv, &names, false, false, &Installer::Pip).unwrap();
    let kinds: Vec<Kind> = r.removed.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, [Kind::Directory, Kind::Link]);
    assert!(!ac.join("a/b").exists() && ac.join("a/keep").exists());
    assert!(!ac.join("c").exists(), "empty namespace left behind");
    assert!(checkout.join("galaxy.yml").exists(), "checkout removed");
}

#[test]
fn location_defaults() {
    let t = tempfile::tempdir().unwrap();
    let cwd = t.path();
    let e = location(None, None, None, cwd).unwrap_err();
    assert!(e.to_string().starts_with("no virtualenv"), "{e}");
    std::fs::create_dir(cwd.join(".venv")).unwrap();
    assert_eq!(
        location(None, None, None, cwd).unwrap(),
        Location::Venv(cwd.join(".venv"))
    );
    let p = Path::new("/x");
    assert_eq!(
        location(None, Some(p), Some("/v"), cwd).unwrap(),
        Location::CollectionsPath(p.into())
    );
    assert_eq!(
        location(None, None, Some("/v"), cwd).unwrap(),
        Location::Venv("/v".into())
    );
}
