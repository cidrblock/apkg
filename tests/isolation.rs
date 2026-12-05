//! `apkg install --isolation` end to end: a stray copy of the collection in
//! `~/.ansible/collections` is reported, `cfg` writes `./ansible.cfg` so it
//! no longer counts, `restrictive` refuses to install. The last test proves
//! with real ansible-core (uv + PyPI; set APKG_TEST_NO_PYPI to skip) that
//! the stray copy wins until `--isolation cfg`.

mod common;

use std::path::Path;
use std::process::Output;

use common::{apkg, ok, project};

fn run(home: &Path, cwd: &Path, env: &[(&str, String)], args: &[&str]) -> Output {
    let mut cmd = apkg(home);
    cmd.current_dir(cwd)
        .env_remove("VIRTUAL_ENV")
        .env_remove("ANSIBLE_CONFIG")
        .env_remove("ANSIBLE_HOME")
        .env_remove("ANSIBLE_COLLECTIONS_PATH")
        .env_remove("ANSIBLE_COLLECTIONS_PATHS")
        .env_remove("APKG_ISOLATION")
        .env("APKG_NO_UPDATE_CHECK", "1")
        .env("APKG_CACHE_DIR", home.join("cache"));
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.args(args).output().unwrap()
}

fn json(o: Output) -> serde_json::Value {
    serde_json::from_slice(&ok(o).stdout).unwrap()
}

/// A stray, older `acme.demo` with no modules in `~/.ansible/collections`.
fn stray(home: &Path) {
    let dir = home.join(".ansible/collections/ansible_collections/acme/demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("MANIFEST.json"),
        r#"{"collection_info": {"namespace": "acme", "name": "demo", "version": "0.0.1"}}"#,
    )
    .unwrap();
}

#[test]
fn collections_path_installs() {
    let home = tempfile::tempdir().unwrap();
    stray(home.path());
    let proj = project("collection");
    let work = tempfile::tempdir().unwrap();
    let src = proj.path().display().to_string();

    // Default (warn): `cols` is not on ansible-core's path.
    let r = json(run(
        home.path(),
        work.path(),
        &[],
        &["--json", "install", &src, "-p", "cols"],
    ));
    let iso = &r["isolation"];
    assert_eq!(iso["mode"], "warn");
    assert!(
        iso["warnings"][0]
            .as_str()
            .unwrap()
            .contains("not on ansible-core"),
        "{r}"
    );

    // On the path after the stray copy: shadowed.
    let user = home
        .path()
        .join(".ansible/collections")
        .display()
        .to_string();
    let var = format!("{user}:cols");
    let env = [("ANSIBLE_COLLECTIONS_PATH", var)];
    let r = json(run(
        home.path(),
        work.path(),
        &env,
        &["--json", "install", &src, "-p", "cols"],
    ));
    let shadow = &r["isolation"]["shadows"][0];
    assert_eq!(shadow["fqcn"], "acme.demo");
    assert_eq!(shadow["version"], "0.0.1");
    assert_eq!(shadow["installed"], "1.0.0");
    let human = ok(run(
        home.path(),
        work.path(),
        &env,
        &["install", &src, "-p", "cols"],
    ));
    let text = common::stdout(&human);
    assert!(text.contains("1 installed collection is hidden"), "{text}");

    // cfg: ./ansible.cfg points at cols; nothing else is searched.
    let r = json(run(
        home.path(),
        work.path(),
        &[],
        &[
            "--json",
            "install",
            &src,
            "-p",
            "cols",
            "--isolation",
            "cfg",
        ],
    ));
    assert_eq!(r["isolation"]["ansible_cfg"]["action"], "created");
    assert!(r["isolation"].get("shadows").is_none(), "{r}");
    assert!(r["isolation"].get("warnings").is_none(), "{r}");
    let cfg = std::fs::read_to_string(work.path().join("ansible.cfg")).unwrap();
    assert_eq!(cfg, "[defaults]\ncollections_path = cols\n");

    // restrictive (ade's --im spelling): refuses, writes nothing.
    let o = run(
        home.path(),
        work.path(),
        &[("ANSIBLE_COLLECTIONS_PATH", user.clone())],
        &["install", &src, "-p", "cols2", "--im", "restrictive"],
    );
    assert!(!o.status.success());
    assert!(
        common::stderr(&o).contains("acme.demo 0.0.1"),
        "{}",
        common::stderr(&o)
    );
    assert!(!work.path().join("cols2").exists());
}

#[test]
fn ansible_core_uses_the_stray_copy_until_cfg() {
    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        eprintln!("uv or PyPI not available; skipping");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    stray(home.path());
    let proj = project("collection");
    let col = proj.path();
    // ansible-doc exits 0 even when the plugin is missing; it warns instead.
    let found = |cwd: &Path| {
        let o = std::process::Command::new(col.join(".venv/bin/ansible-doc"))
            .args(["-t", "module", "acme.demo.ping"])
            .current_dir(cwd)
            .env("HOME", home.path())
            .env_remove("ANSIBLE_CONFIG")
            .env_remove("ANSIBLE_COLLECTIONS_PATH")
            .output()
            .unwrap();
        o.status.success() && common::stdout(&o).contains("Returns pong")
    };

    let r = json(run(
        home.path(),
        col,
        &[],
        &["--json", "install", "-e", ".", "--ansible-core", "2.19"],
    ));
    assert_eq!(r["isolation"]["shadows"][0]["fqcn"], "acme.demo", "{r}");
    // The stray copy (no modules) wins: ansible-core cannot find the module.
    assert!(!found(col));

    let r = json(run(
        home.path(),
        col,
        &[],
        &[
            "--json",
            "install",
            "-e",
            ".",
            "--ansible-core",
            "2.19",
            "--isolation",
            "cfg",
        ],
    ));
    assert_eq!(r["isolation"]["ansible_cfg"]["value"], ".");
    assert!(r["isolation"].get("shadows").is_none(), "{r}");
    assert!(found(col));
}
