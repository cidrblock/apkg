//! Local checkouts as targets: `./dir[extras]`, copies, extras, bindep.

use std::path::Path;

use crate::install::archive::Archive;
use crate::install::requirements;
use crate::install::target::Target;
use crate::install::{local, pyreqs, system};

fn checkout(dir: &Path) {
    std::fs::create_dir_all(dir.join("plugins/modules")).unwrap();
    std::fs::create_dir_all(dir.join(".tox/py")).unwrap();
    std::fs::create_dir_all(dir.join("plugins/__pycache__")).unwrap();
    std::fs::write(
        dir.join("galaxy.yml"),
        "namespace: acme\nname: demo\nversion: 1.0.0\nreadme: README.md\nauthors: [A]\n",
    )
    .unwrap();
    std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
    std::fs::write(dir.join("plugins/modules/m.py"), "x = 1\n").unwrap();
    std::fs::write(dir.join("plugins/__pycache__/m.cpython-312.pyc"), "junk").unwrap();
    std::fs::write(dir.join(".tox/py/junk"), "junk").unwrap();
    std::fs::write(dir.join("test-requirements.txt"), "pytest\n-r more.txt\n").unwrap();
    std::fs::write(dir.join("more.txt"), "pytest-mock\n").unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = 'x'\n[project.optional-dependencies]\nlint = ['ruff>=0.5']\n",
    )
    .unwrap();
    std::fs::write(dir.join("bindep.txt"), "# comment\ngcc [platform:rpm]\n\n").unwrap();
}

fn names(a: &Archive) -> Vec<&str> {
    a.files.keys().map(String::as_str).collect()
}

#[test]
fn dir_targets_and_extras() {
    let p = |s: &str| Target::parse(s).unwrap();
    assert_eq!(
        p("."),
        Target::Dir {
            dir: ".".into(),
            extras: vec![]
        }
    );
    assert_eq!(
        p("./col[test, lint]"),
        Target::Dir {
            dir: "./col".into(),
            extras: vec!["test".into(), "lint".into()]
        }
    );
    assert_eq!(p("/abs/col").label(), "/abs/col");
    assert_eq!(Target::editable(".[test]").unwrap().label(), "-e .[test]");
    // Not a directory: still a registry reference.
    assert!(matches!(
        p("quay.io/acme/collections/acme/demo:1.0.0"),
        Target::Reference { .. }
    ));
    for bad in [".[", ".[]", ".[a b]", "./x[test"] {
        assert!(Target::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn copy_without_git_skips_junk() {
    let dir = tempfile::tempdir().unwrap();
    checkout(dir.path());
    let f = local::snapshot(dir.path(), &["test".into()]).unwrap();
    assert!(f.mutable);
    assert!(f.archive.local.is_none());
    assert_eq!(f.extras, ["test"]);
    assert!(f.digest.starts_with("sha256:"));
    // Written from galaxy.yml, as in a built collection.
    let manifest: serde_json::Value =
        serde_json::from_slice(&f.archive.files["MANIFEST.json"].data).unwrap();
    assert_eq!(manifest["collection_info"]["name"], f.archive.info.name);
    assert_eq!(
        names(&f.archive),
        [
            "MANIFEST.json",
            "README.md",
            "bindep.txt",
            "galaxy.yml",
            "more.txt",
            "plugins/modules/m.py",
            "pyproject.toml",
            "test-requirements.txt"
        ]
    );
    // Same content, same digest; a change changes it.
    let again = local::snapshot(dir.path(), &[]).unwrap();
    assert_eq!(again.digest, f.digest);
    std::fs::write(dir.path().join("plugins/modules/m.py"), "x = 2\n").unwrap();
    assert_ne!(local::snapshot(dir.path(), &[]).unwrap().digest, f.digest);
}

#[test]
fn copy_in_git_uses_ls_files() {
    let dir = tempfile::tempdir().unwrap();
    checkout(dir.path());
    std::fs::write(dir.path().join(".gitignore"), "ignored.txt\n").unwrap();
    std::fs::write(dir.path().join("ignored.txt"), "no").unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "galaxy.yml", "README.md", ".gitignore"]);
    let f = local::snapshot(dir.path(), &[]).unwrap();
    let files = names(&f.archive);
    // Tracked and untracked-but-not-ignored; ignored files stay out.
    assert!(files.contains(&"plugins/modules/m.py"), "{files:?}");
    assert!(files.contains(&".gitignore"));
    assert!(!files.contains(&"ignored.txt"));
}

#[test]
fn extras_files_and_pyproject() {
    let dir = tempfile::tempdir().unwrap();
    checkout(dir.path());
    let a = local::snapshot(dir.path(), &[]).unwrap().archive;
    let test = pyreqs::extra(&a, "test").unwrap();
    assert_eq!(test.source.as_deref(), Some("test-requirements.txt"));
    assert_eq!(test.requires, ["pytest", "pytest-mock"]);
    let lint = pyreqs::extra(&a, "lint").unwrap();
    assert_eq!(lint.requires, ["ruff>=0.5"]);
    assert!(pyreqs::extra(&a, "docs").is_none());
}

#[test]
fn declared_system_packages() {
    let dir = tempfile::tempdir().unwrap();
    checkout(dir.path());
    let a = local::snapshot(dir.path(), &[]).unwrap().archive;
    assert_eq!(
        system::declared(&a).unwrap(),
        ["gcc [platform:rpm]".to_owned()]
    );
    std::fs::create_dir_all(dir.path().join("meta")).unwrap();
    std::fs::write(
        dir.path().join("meta/execution-environment.yml"),
        "dependencies:\n  system:\n    - libssh-devel [platform:rpm]\n",
    )
    .unwrap();
    let a = local::snapshot(dir.path(), &[]).unwrap().archive;
    assert_eq!(
        system::declared(&a).unwrap(),
        ["libssh-devel [platform:rpm]".to_owned()]
    );
}

#[test]
fn requirements_type_dir() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("requirements.yml");
    std::fs::write(&file, "collections:\n  - name: ./col\n    type: dir\n").unwrap();
    let reqs = requirements::read(&file).unwrap();
    assert_eq!(
        reqs.targets,
        [Target::Dir {
            dir: "./col".into(),
            extras: vec![]
        }]
    );
}
