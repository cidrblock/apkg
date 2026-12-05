//! ade's command line: the binary started as `ade`, and `apkg ade`.
//! The install test runs tox-ansible's exact command and needs uv and PyPI
//! (jmespath); set APKG_TEST_NO_PYPI to skip it.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{ok, project, stderr, stdout};

/// A link named `ade` to the apkg binary.
fn ade_link(dir: &Path) -> PathBuf {
    let link = dir.join("ade");
    #[cfg(unix)]
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_apkg"), &link).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(env!("CARGO_BIN_EXE_apkg"), &link).unwrap();
    link
}

fn ade(bin: &Path, home: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(bin)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("VIRTUAL_ENV")
        .env_remove("ANSIBLE_CONFIG")
        .env_remove("ANSIBLE_HOME")
        .env("APKG_NO_UPDATE_CHECK", "1")
        .env("APKG_CACHE_DIR", home.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn version_and_exit_codes() {
    let t = tempfile::tempdir().unwrap();
    let bin = ade_link(t.path());
    let o = ok(ade(&bin, t.path(), t.path(), &["--version"]));
    // Alone on the line: callers compare it with a minimum version.
    assert_eq!(stdout(&o), format!("{}\n", apkg::ade::ADE_VERSION));
    let apkg_bin = Path::new(env!("CARGO_BIN_EXE_apkg"));
    let o = ok(ade(apkg_bin, t.path(), t.path(), &["ade", "-V"]));
    assert_eq!(stdout(&o).trim(), apkg::ade::ADE_VERSION);

    // ade's sanity errors exit 1; usage errors exit 2, as argparse.
    let o = ade(&bin, t.path(), t.path(), &["install", "-e", "a.b", "c.d"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("single collection specifier"));
    let o = ade(
        &bin,
        t.path(),
        t.path(),
        &["install", "--im", "bogus", "a.b"],
    );
    assert_eq!(o.status.code(), Some(2));
    let o = ade(&bin, t.path(), t.path(), &["list", "--venv", "missing"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn tox_ansible_install_then_manage() {
    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        eprintln!("uv or PyPI not available; skipping");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let bins = tempfile::tempdir().unwrap();
    let bin = ade_link(bins.path());
    let co = project("collection");
    let c = co.path();
    let venv = home.path().join("tox-env");
    let v = venv.to_str().unwrap();
    let log = home.path().join("ade.log");

    // tox-ansible: `ade install -e --venv ENV --acv V --no-seed --im none .`
    let o = ok(ade(
        &bin,
        home.path(),
        c,
        &[
            "install",
            "-e",
            "--venv",
            v,
            "--acv",
            "none",
            "--no-seed",
            "--im",
            "none",
            ".",
            "--lf",
            log.to_str().unwrap(),
        ],
    ));
    let out = stdout(&o);
    assert!(
        out.contains("Note: All required system packages are installed."),
        "{out}"
    );
    assert!(std::fs::read_to_string(&log).unwrap().contains("acme.demo"));

    let o = ok(ade(&bin, home.path(), c, &["list", "--venv", v]));
    assert!(stdout(&o).contains("acme.demo"), "{}", stdout(&o));

    let o = ok(ade(&bin, home.path(), c, &["inspect", "--venv", v]));
    let j: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let info = &j["acme.demo"]["collection_info"];
    assert_eq!(info["name"], "demo");
    assert!(
        info["requirements"]["python"]["requirements"].is_array(),
        "{j}"
    );

    // Uninstall by path: the name comes from galaxy.yml.
    ok(ade(&bin, home.path(), c, &["uninstall", "--venv", v, "."]));
    let o = ok(ade(&bin, home.path(), c, &["inspect", "--venv", v]));
    assert_eq!(stdout(&o).trim(), "{}");
    assert!(c.join("galaxy.yml").exists(), "checkout removed");
}
