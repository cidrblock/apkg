//! `apkg install` from a Galaxy server: a local fake of the v3 API,
//! configured through ansible.cfg the way ansible-galaxy reads it.

mod common;
#[path = "galaxy/fake.rs"]
mod fake;

use std::path::Path;
use std::process::Output;

use common::{apkg, ok, stderr, stdout};

const DEMO: &str = "acme-demo-1.0.0.tar.gz";
const APP: &str = "acme-app-1.0.0.tar.gz";

fn names(out: &Output) -> Vec<String> {
    let r: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", stdout(out)));
    r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["reference"].as_str().unwrap().to_owned())
        .collect()
}

fn install(home: &Path, work: &Path, cfg: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = apkg(home);
    if let Some(c) = cfg {
        cmd.env("ANSIBLE_CONFIG", c);
    }
    cmd.env("APKG_CACHE_DIR", work.join("cache"))
        .current_dir(work)
        .args(["--json", "install"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn install_from_galaxy_with_dependencies() {
    let work = tempfile::tempdir().unwrap();
    let w = work.path();
    let demo = fake::tarball("collection", DEMO, w);
    let app = fake::tarball("collection-app", APP, w);
    let url = fake::galaxy(&[("acme.demo", &demo), ("acme.app", &app)], false);
    let cfg = fake::ansible_cfg(w, &url);
    let host = url.trim_start_matches("http://");
    let home = tempfile::tempdir().unwrap();

    let out = ok(install(
        home.path(),
        w,
        Some(&cfg),
        &["acme.app", "-p", "cols"],
    ));
    assert_eq!(
        names(&out),
        [
            format!("{host}/acme.app:1.0.0"),
            format!("{host}/acme.demo:1.0.0")
        ]
    );
    assert!(
        w.join("cols/ansible_collections/acme/demo/MANIFEST.json")
            .is_file()
    );

    // --server URL with no ansible.cfg: the token file's token is used.
    std::fs::create_dir_all(home.path().join(".ansible")).unwrap();
    std::fs::write(
        home.path().join(".ansible/galaxy_token"),
        format!("token: {}\n", fake::TOKEN),
    )
    .unwrap();
    std::fs::remove_file(&cfg).unwrap();
    let out = ok(install(
        home.path(),
        w,
        None,
        &["--dry-run", "acme.demo", "-s", &url, "-p", "cols2"],
    ));
    assert_eq!(names(&out), [format!("{host}/acme.demo:1.0.0")]);
}

#[test]
fn galaxy_failures_are_explained() {
    let work = tempfile::tempdir().unwrap();
    let w = work.path();
    let demo = fake::tarball("collection", DEMO, w);
    let home = tempfile::tempdir().unwrap();

    let url = fake::galaxy(&[("acme.demo", &demo)], true);
    let cfg = fake::ansible_cfg(w, &url);
    let o = install(home.path(), w, Some(&cfg), &["acme.demo", "-p", "cols"]);
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("does not match its sha256"),
        "{}",
        stderr(&o)
    );
    assert!(!w.join("cols/ansible_collections/acme/demo").exists());

    let url = fake::galaxy(&[("acme.demo", &demo)], false);
    let cfg = fake::ansible_cfg(w, &url);
    // 0.9.0 is served with the 1.0.0 tarball.
    let o = install(
        home.path(),
        w,
        Some(&cfg),
        &["acme.demo:<1.0.0", "-p", "cols"],
    );
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("the tarball says version 1.0.0"),
        "{}",
        stderr(&o)
    );

    let o = install(home.path(), w, Some(&cfg), &["acme.nope", "-p", "cols"]);
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("acme.nope not found (fake: not on"),
        "{}",
        stderr(&o)
    );

    // Wrong token: an authentication error, not "not found".
    std::fs::write(
        &cfg,
        format!("[galaxy]\nserver_list = fake\n[galaxy_server.fake]\nurl = {url}/\ntoken = bad\n"),
    )
    .unwrap();
    let o = install(home.path(), w, Some(&cfg), &["acme.demo", "-p", "cols"]);
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("check the server's token"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn install_tarball_file_and_requirements_source() {
    let work = tempfile::tempdir().unwrap();
    let w = work.path();
    let demo = fake::tarball("collection", DEMO, w);
    let home = tempfile::tempdir().unwrap();

    let out = ok(install(home.path(), w, None, &[DEMO, "-p", "cols"]));
    assert_eq!(
        names(&out),
        [demo
            .display()
            .to_string()
            .replace(&format!("{}/", w.display()), "")]
    );
    assert!(w.join("cols/ansible_collections/acme/demo").is_dir());

    let url = fake::galaxy(&[("acme.demo", &demo)], false);
    let host = url.trim_start_matches("http://");
    std::fs::write(
        w.join("requirements.yml"),
        format!("collections:\n  - name: acme.demo\n    source: {url}\n"),
    )
    .unwrap();
    std::fs::create_dir_all(home.path().join(".ansible")).unwrap();
    std::fs::write(
        home.path().join(".ansible/galaxy_token"),
        format!("token: {}\n", fake::TOKEN),
    )
    .unwrap();
    let out = ok(install(
        home.path(),
        w,
        None,
        &["-r", "requirements.yml", "-p", "cols3"],
    ));
    assert_eq!(names(&out), [format!("{host}/acme.demo:1.0.0")]);
}
