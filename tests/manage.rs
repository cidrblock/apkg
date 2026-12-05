//! `apkg list`, `tree`, `check` and `uninstall` against a virtualenv that
//! uv really installed into: a copied collection and an editable one that
//! depends on it. Needs uv and PyPI (jmespath); set APKG_TEST_NO_PYPI to
//! skip.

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

fn names(list: &serde_json::Value) -> Vec<(String, String)> {
    list["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["fqcn"].as_str().unwrap().into(),
                c["kind"].as_str().unwrap().into(),
            )
        })
        .collect()
}

#[test]
fn manage_a_real_venv() {
    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        eprintln!("uv or PyPI not available; skipping");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let w = work.path();
    let demo = project("collection");
    let other = project("collection");
    let galaxy = other.path().join("galaxy.yml");
    let text = std::fs::read_to_string(&galaxy).unwrap();
    let text = text.replace("namespace: acme", "namespace: zeta")
        + "dependencies:\n  acme.demo: '>=1.0.0'\n";
    std::fs::write(&galaxy, text).unwrap();
    let (d, o) = (
        demo.path().to_str().unwrap(),
        other.path().to_str().unwrap(),
    );
    let base = [
        "install",
        "--venv",
        ".venv",
        "--ansible-core",
        "none",
        "--no-system-check",
    ];
    ok(run(home.path(), w, &[&base[..], &[d]].concat()));
    ok(run(
        home.path(),
        w,
        &[&base[..], &["--no-deps", "-e", o]].concat(),
    ));

    // ./.venv is the default location.
    let list = json(run(home.path(), w, &["--json", "list"]));
    assert_eq!(
        names(&list),
        [
            ("acme.demo".into(), "wheel".into()),
            ("zeta.demo".into(), "editable".into())
        ]
    );

    let tree = json(run(home.path(), w, &["--json", "tree"]));
    assert_eq!(tree["roots"][0]["fqcn"], "zeta.demo");
    assert_eq!(tree["roots"][0]["dependencies"][0]["fqcn"], "acme.demo");

    let check = json(run(home.path(), w, &["--json", "check"]));
    assert_eq!(check["problems"].as_array().unwrap().len(), 0, "{check}");

    let refused = run(home.path(), w, &["uninstall", "acme.demo"]);
    assert!(!refused.status.success());
    assert!(common::stderr(&refused).contains("needed by zeta.demo"));

    // --force leaves zeta.demo with an unmet dependency, which check finds.
    let r = json(run(
        home.path(),
        w,
        &["--json", "uninstall", "acme.demo", "--force"],
    ));
    assert_eq!(r["broken"][0], "zeta.demo");
    let o = run(home.path(), w, &["--json", "check"]);
    assert!(!o.status.success());
    let check: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(check["problems"][0]["collection"], "zeta.demo", "{check}");

    ok(run(home.path(), w, &["uninstall", "zeta.demo"]));
    let list = json(run(home.path(), w, &["--json", "list"]));
    assert!(names(&list).is_empty(), "{list}");
    assert!(other.path().join("galaxy.yml").exists(), "checkout removed");
}
