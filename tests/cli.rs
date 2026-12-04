//! Binary-level tests that need neither Podman nor a registry. The
//! collection pipeline runs against a stand-in `ansible-galaxy`.

mod common;

use common::{apkg, ok, project, stderr, stdout};

#[test]
fn help_lists_subcommands() {
    let home = tempfile::tempdir().unwrap();
    let out = ok(apkg(home.path()).arg("--help").output().unwrap());
    for cmd in ["build", "publish", "inspect", "doctor"] {
        assert!(stdout(&out).contains(cmd), "missing {cmd}");
    }
    let out = ok(apkg(home.path()).arg("--version").output().unwrap());
    assert!(stdout(&out).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn build_without_project_files_fails_clearly() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = apkg(home.path())
        .args(["build", "--path"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no execution-environment.yml or galaxy.yml"));
}

#[test]
fn collection_build_writes_tarball_and_catalog() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let out = ok(apkg(home.path())
        .args(["--json", "build", "--runtime", "host", "--path"])
        .arg(proj.path())
        .output()
        .unwrap());
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["kind"], "collection");
    let out_dir = proj.path().join(".apkg-out");
    assert!(out_dir.join("acme-demo-1.0.0.tar.gz").is_file());
    assert!(!out_dir.join("src").exists(), "staging dir removed");
    let catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out_dir.join("catalog.json")).unwrap()).unwrap();
    assert_eq!(catalog["kind"], "collection");
    assert_eq!(catalog["collection"]["namespace"], "acme");

    // A second build must not pack the first build's output.
    ok(apkg(home.path())
        .args(["build", "--runtime", "host", "--path"])
        .arg(proj.path())
        .output()
        .unwrap());
    let t = apkg::collection::Tarball::read(&out_dir.join("acme-demo-1.0.0.tar.gz")).unwrap();
    assert_eq!(
        t.file_count, 6,
        "MANIFEST, FILES, README, ping.py, requirements.txt, meta/runtime.yml only"
    );
}

#[test]
fn inspect_prints_collection_catalog() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    ok(apkg(home.path())
        .args(["build", "--runtime", "host", "--path"])
        .arg(proj.path())
        .output()
        .unwrap());
    let tarball = proj.path().join(".apkg-out/acme-demo-1.0.0.tar.gz");
    let out = ok(apkg(home.path())
        .arg("inspect")
        .arg(&tarball)
        .output()
        .unwrap());
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["collection"]["name"], "demo");
    assert!(v["sha256"].as_str().unwrap().starts_with("sha256:"));
}

#[test]
fn publish_dry_run_shows_manifest_without_network() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let out = ok(apkg(home.path())
        .args([
            "--json",
            "publish",
            "--runtime",
            "host",
            "--registry",
            "registry.invalid/platform",
            "--dry-run",
            "--path",
        ])
        .arg(proj.path())
        .output()
        .unwrap());
    let r: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(r["dry_run"], true);
    assert_eq!(
        r["reference"],
        "registry.invalid/platform/collections/acme/demo:1.0.0"
    );
    let m = &r["manifest"];
    assert_eq!(m["artifactType"], "application/vnd.ansible.collection");
    assert_eq!(
        m["config"]["mediaType"],
        "application/vnd.ansible.collection.manifest.v1+json"
    );
    assert_eq!(
        m["layers"][0]["mediaType"],
        "application/vnd.ansible.collection.tar+gzip"
    );
    assert_eq!(
        m["annotations"]["org.opencontainers.image.title"],
        "acme.demo"
    );
    assert!(
        proj.path().join(".apkg-out").exists(),
        "dry run keeps output"
    );
}

#[test]
fn publish_without_registry_is_actionable() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let out = apkg(home.path())
        .args(["publish", "--runtime", "host", "--path"])
        .arg(proj.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--registry"), "{}", stderr(&out));
}

#[test]
fn host_runtime_without_tools_fails() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("ee");
    let out = apkg(home.path())
        .env("PATH", "/nonexistent")
        .args(["build", "--runtime", "host", "--path"])
        .arg(proj.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("ansible-builder"), "{}", stderr(&out));
}

#[test]
fn index_dry_run_lists_platform_images() {
    let home = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    std::fs::write(
        proj.path().join("apkg.toml"),
        "[ee]\nname = \"net\"\nplatforms = [\"linux/amd64\", \"linux/arm64\"]\n",
    )
    .unwrap();
    let out = common::ok(
        common::apkg(home.path())
            .args([
                "index",
                "--dry-run",
                "--tag",
                "2.0",
                "--registry",
                "r.io/team",
                "--path",
            ])
            .arg(proj.path())
            .output()
            .unwrap(),
    );
    let text = common::stdout(&out);
    assert!(
        text.contains("would publish: r.io/team/ee/net:2.0"),
        "{text}"
    );
    assert!(text.contains("read r.io/team/ee/net:2.0-amd64"), "{text}");
    assert!(text.contains("read r.io/team/ee/net:2.0-arm64"), "{text}");
    assert!(
        text.contains("push image index r.io/team/ee/net:2.0 for linux/amd64, linux/arm64"),
        "{text}"
    );
}

#[test]
fn platform_flag_is_rejected_for_collections() {
    let home = tempfile::tempdir().unwrap();
    let proj = common::project("collection");
    let out = common::apkg(home.path())
        .args([
            "build",
            "--runtime",
            "host",
            "--platform",
            "linux/arm64",
            "--path",
        ])
        .arg(proj.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("only to execution environments"), "{err}");
}

#[test]
fn bad_platform_is_reported() {
    let home = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    let out = common::apkg(home.path())
        .args([
            "index",
            "--dry-run",
            "--registry",
            "r.io",
            "--platform",
            "arm64",
            "--path",
        ])
        .arg(proj.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("expected os/arch"), "{err}");
}

#[test]
fn install_explains_missing_registry_and_destination() {
    let home = tempfile::tempdir().unwrap();
    let o = apkg(home.path())
        .args(["install", "cisco.ios", "-p", "x"])
        .current_dir(home.path())
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(stderr(&o).contains("needs a registry"), "{}", stderr(&o));

    let o = apkg(home.path())
        .args(["install", "cisco.ios", "--registry", "localhost:1"])
        .current_dir(home.path())
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(stderr(&o).contains("--wheel-dir"), "{}", stderr(&o));

    let o = apkg(home.path())
        .args(["install", "Not.Valid"])
        .output()
        .unwrap();
    assert!(!o.status.success());
}

#[test]
fn install_dry_run_ee_shows_command() {
    let home = tempfile::tempdir().unwrap();
    let o = ok(apkg(home.path())
        .args([
            "--json",
            "install",
            "--dry-run",
            "--registry",
            "quay.io/me",
            "ee:net:1.0",
        ])
        .current_dir(home.path())
        .output()
        .unwrap());
    let r: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(r["items"][0]["action"], "would pull");
    assert_eq!(
        r["items"][0]["command"],
        "podman pull quay.io/me/ee/net:1.0"
    );
}
