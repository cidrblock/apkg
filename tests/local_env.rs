//! `apkg install ./dir` end to end with uv: a copied (non-editable) local
//! checkout with an extra, a chosen ansible-core, the default ./.venv, the
//! `--python` check, and reinstall after an edit. Needs uv and PyPI; set
//! APKG_TEST_NO_PYPI to skip.

mod common;

use std::path::Path;
use std::process::Output;

use common::{apkg, ok, project};

fn run(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    apkg(home)
        .current_dir(cwd)
        .env_remove("VIRTUAL_ENV")
        .env("APKG_NO_UPDATE_CHECK", "1")
        .env("APKG_CACHE_DIR", home.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

fn json(o: Output) -> serde_json::Value {
    serde_json::from_slice(&ok(o).stdout).unwrap()
}

fn python(venv: &Path, code: &str) -> String {
    let out = std::process::Command::new(venv.join("bin/python"))
        .args(["-c", code])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", common::stderr(&out));
    common::stdout(&out).trim().to_owned()
}

/// Every cached wheel with its modification time.
fn wheel_mtimes(cache: &Path) -> Vec<(std::path::PathBuf, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![cache.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "whl") {
                out.push((p.clone(), e.metadata().unwrap().modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn local_checkout_into_default_venv() {
    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        eprintln!("uv or PyPI not available; skipping");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let col = proj.path();
    std::fs::write(col.join("test-requirements.txt"), "six\n").unwrap();
    std::fs::write(col.join("bindep.txt"), "zzz-apkg-no-such-package\n").unwrap();

    let r = json(run(
        home.path(),
        col,
        &["--json", "install", ".[test]", "--ansible-core", "2.19"],
    ));
    let venv = col.join(".venv");
    assert_eq!(r["venv"], venv.display().to_string());
    assert!(
        r["ansible_core"].as_str().unwrap().starts_with("2.19."),
        "{r}"
    );
    let item = &r["items"][0];
    assert_eq!(item["name"], "acme.demo");
    let requires: Vec<&str> = item["requires"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(requires.contains(&"six"), "{requires:?}");
    assert_eq!(r["system"]["declared_by"][0], "acme.demo");
    assert_eq!(
        python(
            &venv,
            "import six, ansible, ansible_collections.acme.demo; print(ansible.__version__[:4])"
        ),
        "2.19"
    );

    // An unchanged wheel is not rewritten, so uv's cache (keyed by path and
    // modification time) is hit on the next install.
    let wheels = wheel_mtimes(&home.path().join("cache"));
    assert!(!wheels.is_empty());
    ok(run(
        home.path(),
        col,
        &[
            "install",
            ".[test]",
            "--venv",
            "second",
            "--no-system-check",
        ],
    ));
    assert_eq!(wheel_mtimes(&home.path().join("cache")), wheels);

    // A copy, not a link: an edit shows up only after reinstalling, which
    // happens even though the version did not change.
    let module = col.join("plugins/modules/ping.py");
    let installed = python(
        &venv,
        "import ansible_collections.acme.demo.plugins.modules.ping as m; print(m.__file__)",
    );
    assert!(installed.contains("site-packages"), "{installed}");
    std::fs::write(&module, "# edited\n").unwrap();
    assert_ne!(std::fs::read_to_string(&installed).unwrap(), "# edited\n");
    ok(run(
        home.path(),
        col,
        &["install", ".", "--no-system-check"],
    ));
    assert_eq!(std::fs::read_to_string(&installed).unwrap(), "# edited\n");

    // The venv's Python is checked against --python.
    let o = run(home.path(), col, &["install", ".", "--python", "2.7"]);
    assert!(!o.status.success());
    assert!(
        common::stderr(&o).contains("uses Python"),
        "{}",
        common::stderr(&o)
    );

    // A missing extra is an error naming the files looked for.
    let o = run(home.path(), col, &["install", ".[docs]"]);
    assert!(!o.status.success());
    assert!(
        common::stderr(&o).contains("docs-requirements.txt"),
        "{}",
        common::stderr(&o)
    );
}
