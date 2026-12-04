//! End-to-end tests against a real OCI registry. Skipped unless
//! `APKG_TEST_REGISTRY` names a plain-HTTP registry (e.g. `localhost:5000`
//! running zot or distribution/registry). CI provides one.

mod common;

use std::collections::BTreeMap;

use apkg::config::Registry;
use apkg::oci::{Artifact, Blob, OciClient};
use common::{apkg, ok, project, stdout, test_registry};

macro_rules! registry_or_skip {
    () => {
        match test_registry() {
            Some(r) => r,
            None => {
                eprintln!("APKG_TEST_REGISTRY not set; skipping");
                return;
            }
        }
    };
}

fn unique(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}{nanos}")
}

#[test]
fn collection_publish_end_to_end() {
    let reg = registry_or_skip!();
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let prefix = unique("e2e");
    let out = ok(apkg(home.path())
        .args([
            "--json",
            "publish",
            "--runtime",
            "host",
            "--insecure",
            "--registry",
        ])
        .arg(format!("{reg}/{prefix}"))
        .arg("--path")
        .arg(proj.path())
        .output()
        .unwrap());
    let r: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let digest = r["published"][0]["digest"].as_str().unwrap().to_owned();
    assert!(!proj.path().join(".apkg-out").exists(), "publish cleans up");

    let registry = Registry::parse(&format!("http://{reg}/{prefix}"), true).unwrap();
    let client = OciClient::new(&registry).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let raw = rt
        .block_on(client.pull_manifest_raw("collections/acme/demo", "1.0.0"))
        .unwrap();
    assert_eq!(
        apkg::oci::sha256_digest(&raw),
        digest,
        "reported digest is stored digest"
    );
    let m: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(m["artifactType"], "application/vnd.ansible.collection");
    assert_eq!(m["layers"].as_array().unwrap().len(), 2, "tarball + README");
    assert_eq!(
        m["annotations"]["org.opencontainers.image.version"],
        "1.0.0"
    );
}

/// The EE publish path minus Podman: tag an image manifest, annotate it,
/// attach a catalog referrer, and discover it again.
#[test]
fn annotate_and_referrer_round_trip() {
    let reg = registry_or_skip!();
    let registry = Registry::parse(&format!("http://{reg}/{}", unique("ee")), true).unwrap();
    let client = OciClient::new(&registry).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let repo = "ee/fake";

    let image = Artifact {
        artifact_type: None,
        config: Blob::new(
            br#"{"architecture":"amd64","os":"linux"}"#.to_vec(),
            "application/vnd.oci.image.config.v1+json",
        ),
        layers: vec![Blob::new(
            b"layer".to_vec(),
            "application/vnd.oci.image.layer.v1.tar",
        )],
        annotations: BTreeMap::new(),
        subject: None,
    };
    rt.block_on(client.push_artifact(repo, Some("1.0"), &image))
        .unwrap();

    let summary = BTreeMap::from([(
        "io.ansible.ee.collections".to_string(),
        "a.b:1.0".to_string(),
    )]);
    let annotated = rt.block_on(client.annotate(repo, "1.0", &summary)).unwrap();
    let raw = rt.block_on(client.pull_manifest_raw(repo, "1.0")).unwrap();
    let m: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(m["annotations"]["io.ansible.ee.collections"], "a.b:1.0");
    assert_eq!(apkg::oci::sha256_digest(&raw), annotated.digest);

    let catalog = apkg::catalog::EeCatalog {
        schema_version: "1.0".into(),
        ..Default::default()
    };
    let ee = apkg::config::EeConfig::default();
    let referrer = apkg::ee::catalog_referrer(
        &catalog,
        &ee,
        annotated.descriptor(),
        "2026-12-04T00:00:00Z",
    )
    .unwrap();
    let pushed = rt
        .block_on(client.push_artifact(repo, None, &referrer))
        .unwrap();

    let index = rt
        .block_on(client.referrers(repo, &annotated.digest, Some(&ee.catalog_artifact_type)))
        .or_else(|_| {
            // Registries without the referrers API: read the fallback tag.
            let tag = apkg::oci::referrers_tag(&annotated.digest);
            rt.block_on(client.pull_index(repo, &tag))
        })
        .unwrap();
    assert!(
        index.manifests.iter().any(|d| d.digest == pushed.digest),
        "catalog referrer discoverable"
    );
}

/// Push a stand-in platform image (config + one layer) with a catalog
/// referrer, as `apkg publish --platform … --no-index` leaves it.
fn push_platform_image(
    rt: &tokio::runtime::Runtime,
    client: &OciClient,
    repo: &str,
    tag: &str,
    arch: &str,
    core: &str,
) {
    let image = Artifact {
        artifact_type: None,
        config: Blob::new(
            format!(r#"{{"architecture":"{arch}","os":"linux"}}"#).into_bytes(),
            "application/vnd.oci.image.config.v1+json",
        ),
        layers: vec![Blob::new(
            format!("layer-{arch}").into_bytes(),
            "application/vnd.oci.image.layer.v1.tar",
        )],
        annotations: BTreeMap::new(),
        subject: None,
    };
    let pushed = rt
        .block_on(client.push_artifact(repo, Some(tag), &image))
        .unwrap();
    let catalog = apkg::catalog::EeCatalog {
        schema_version: "1.0".into(),
        platform: Some(format!("linux/{arch}")),
        ansible: apkg::catalog::AnsibleInfo {
            core_version: core.into(),
            collections: vec![],
        },
        ..Default::default()
    };
    let ee = apkg::config::EeConfig::default();
    let referrer =
        apkg::ee::catalog_referrer(&catalog, &ee, pushed.descriptor(), "2026-12-04T00:00:00Z")
            .unwrap();
    rt.block_on(client.push_artifact(repo, None, &referrer))
        .unwrap();
}

#[test]
fn index_joins_platform_images() {
    let reg = registry_or_skip!();
    let prefix = unique("idx");
    let registry = Registry::parse(&format!("http://{reg}/{prefix}"), true).unwrap();
    let client = OciClient::new(&registry).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let repo = "ee/multi";
    push_platform_image(&rt, &client, repo, "1.0-amd64", "amd64", "2.18.1");
    push_platform_image(&rt, &client, repo, "1.0-arm64", "arm64", "2.18.1");
    // Mislabelled: an amd64 image under the arm/v7 tag.
    push_platform_image(&rt, &client, repo, "1.0-arm-v7", "amd64", "2.18.1");

    let home = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    std::fs::write(proj.path().join("apkg.toml"), "[ee]\nname = \"multi\"\n").unwrap();
    let index = |platforms: &str| {
        apkg(home.path())
            .args([
                "--json",
                "index",
                "--insecure",
                "--tag",
                "1.0",
                "--registry",
            ])
            .arg(format!("{reg}/{prefix}"))
            .arg("--path")
            .arg(proj.path())
            .args(["--platform", platforms])
            .output()
            .unwrap()
    };

    let out = ok(index("linux/amd64,linux/arm64"));
    let r: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let roles: Vec<&str> = r["published"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["index", "catalog"]);

    let idx = rt.block_on(client.pull_index(repo, "1.0")).unwrap();
    assert_eq!(idx.manifests.len(), 2);
    let raw = rt
        .block_on(client.pull_manifest_raw(repo, "1.0-arm64"))
        .unwrap();
    assert_eq!(idx.manifests[1].digest, apkg::oci::sha256_digest(&raw));
    let ann = idx.annotations.unwrap();
    assert_eq!(ann["io.ansible.ee.platforms"], "linux/amd64,linux/arm64");
    assert!(ann.values().any(|v| v == "2.18.1"), "{ann:?}");

    let index_digest = r["published"][0]["digest"].as_str().unwrap().to_owned();
    let ee = apkg::config::EeConfig::default();
    let found = rt
        .block_on(client.discover(repo, &index_digest, &ee.catalog_artifact_type))
        .unwrap();
    assert_eq!(found.len(), 1, "index catalog referrer discoverable");

    let bad = index("linux/arm/v7");
    assert!(!bad.status.success());
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(
        err.contains("built for linux/amd64, not linux/arm/v7"),
        "{err}"
    );

    let missing = index("linux/s390x");
    assert!(!missing.status.success());
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(err.contains("--no-index"), "{err}");
}

/// Publish two versions of the fixture collection, then install them back
/// by name, by range and by full reference, unpacked and as wheels.
#[test]
fn collection_install_end_to_end() {
    let reg = registry_or_skip!();
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let registry = format!("{reg}/{}", unique("inst"));
    let publish = |version: &str| {
        let galaxy = proj.path().join("galaxy.yml");
        let text = std::fs::read_to_string(&galaxy).unwrap();
        let text = text
            .lines()
            .map(|l| {
                if l.starts_with("version:") {
                    format!("version: {version}")
                } else {
                    l.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&galaxy, text).unwrap();
        ok(apkg(home.path())
            .args(["publish", "--runtime", "host", "--insecure", "--registry"])
            .arg(&registry)
            .arg("--path")
            .arg(proj.path())
            .output()
            .unwrap());
    };
    publish("1.0.0");
    publish("1.1.0");

    let out = tempfile::tempdir().unwrap();
    let install = |args: &[&str]| -> serde_json::Value {
        let o = ok(apkg(home.path())
            .env("APKG_CACHE_DIR", home.path().join("cache"))
            .args(["--json", "install", "--insecure", "--registry"])
            .arg(&registry)
            .args(args)
            .current_dir(out.path())
            .output()
            .unwrap());
        serde_json::from_str(&stdout(&o)).unwrap()
    };

    // Latest by name, unpacked and as a wheel.
    let r = install(&["acme.demo", "-p", "cols", "--wheel-dir", "wheels"]);
    let item = &r["items"][0];
    assert_eq!(item["name"], "acme.demo");
    assert_eq!(item["version"], "1.1.0");
    assert_eq!(item["action"], "installed");
    assert_eq!(
        item["requires"],
        serde_json::json!(["ansible-core>=2.15.0", "jmespath>=1.0"])
    );
    let dest = out.path().join("cols/ansible_collections/acme/demo");
    assert!(dest.join("plugins/modules/ping.py").is_file());
    assert!(dest.join("MANIFEST.json").is_file());
    let wheel = out
        .path()
        .join("wheels/ansible_collection_acme_demo-1.1.0-py3-none-any.whl");
    assert!(wheel.is_file());

    // Same again: nothing to do, blob served from the cache.
    let r = install(&["acme.demo", "-p", "cols"]);
    assert_eq!(r["items"][0]["action"], "already installed");

    // A range picks the older version and replaces the install.
    let r = install(&["acme.demo:<1.1", "-p", "cols"]);
    assert_eq!(r["items"][0]["version"], "1.0.0");
    assert_eq!(r["items"][0]["action"], "replaced 1.1.0");

    // A full reference needs no configured registry.
    let o = ok(apkg(home.path())
        .env("APKG_CACHE_DIR", home.path().join("cache"))
        .args(["--json", "install", "--insecure", "--wheel-dir", "w2"])
        .arg(format!("{registry}/collections/acme/demo:1.0.0"))
        .current_dir(out.path())
        .output()
        .unwrap());
    let r: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(r["items"][0]["action"], "wheel written");

    // No match lists what exists.
    let o = apkg(home.path())
        .env("APKG_CACHE_DIR", home.path().join("cache"))
        .args(["install", "--insecure", "-p", "x", "--registry"])
        .arg(&registry)
        .arg("acme.demo:>=2")
        .current_dir(out.path())
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = common::stderr(&o);
    assert!(err.contains("newest: 1.1.0, 1.0.0"), "{err}");

    // pip/uv accept the wheel and put the collection where Ansible looks.
    if apkg::runner::which("uv").is_some() {
        let venv = out.path().join("venv");
        let run = |args: &[&str]| {
            let s = std::process::Command::new("uv")
                .args(args)
                .env("UV_NO_CONFIG", "1")
                .status()
                .unwrap();
            assert!(s.success(), "uv {args:?}");
        };
        run(&["venv", "-q", venv.to_str().unwrap()]);
        let py = venv.join("bin/python");
        run(&[
            "pip",
            "install",
            "-q",
            "--no-deps",
            "--python",
            py.to_str().unwrap(),
            wheel.to_str().unwrap(),
        ]);
        let found = std::process::Command::new(&py)
            .args([
                "-c",
                "import ansible_collections.acme.demo, os; \
                 print(os.path.dirname(ansible_collections.acme.demo.__path__[0]))",
            ])
            .output()
            .unwrap();
        assert!(found.status.success(), "{}", common::stderr(&found));
    }
}

/// A collection with a collection dependency: `--venv` resolves the
/// dependency from the registry and installs both, plus their Python
/// requirements, with one uv call. `--no-deps` installs only what was named.
#[test]
fn collection_install_with_dependencies() {
    let reg = registry_or_skip!();
    let home = tempfile::tempdir().unwrap();
    let registry = format!("{reg}/{}", unique("deps"));
    for fixture in ["collection", "collection-app"] {
        let proj = project(fixture);
        ok(apkg(home.path())
            .args(["publish", "--runtime", "host", "--insecure", "--registry"])
            .arg(&registry)
            .arg("--path")
            .arg(proj.path())
            .output()
            .unwrap());
    }
    let out = tempfile::tempdir().unwrap();
    let install = |args: &[&str]| -> serde_json::Value {
        let o = ok(apkg(home.path())
            .env("APKG_CACHE_DIR", home.path().join("cache"))
            .env_remove("VIRTUAL_ENV")
            .args(["--json", "install", "--insecure", "--registry"])
            .arg(&registry)
            .args(args)
            .current_dir(out.path())
            .output()
            .unwrap());
        serde_json::from_str(&stdout(&o)).unwrap()
    };
    let names = |r: &serde_json::Value| -> Vec<String> {
        r["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                format!(
                    "{} {}",
                    i["name"].as_str().unwrap(),
                    i["version"].as_str().unwrap()
                )
            })
            .collect()
    };

    // Unpacked: the dependency comes along.
    let r = install(&["acme.app", "-p", "cols"]);
    assert_eq!(names(&r), ["acme.app 1.0.0", "acme.demo 1.0.0"]);
    assert_eq!(
        r["items"][1]["required_by"],
        serde_json::json!(["acme.app 1.0.0"])
    );
    let cols = out.path().join("cols/ansible_collections/acme");
    assert!(cols.join("app/plugins/modules/hello.py").is_file());
    assert!(cols.join("demo/plugins/modules/ping.py").is_file());

    // --no-deps: only the named collection, the rest listed.
    let r = install(&["acme.app", "-p", "nodeps", "--no-deps"]);
    assert_eq!(names(&r), ["acme.app 1.0.0"]);
    assert_eq!(
        r["not_followed"],
        serde_json::json!({"acme.demo": ">=1.0.0"})
    );
    assert!(
        !out.path()
            .join("nodeps/ansible_collections/acme/demo")
            .exists()
    );

    // Dry run into a venv: the plan and the command, nothing created.
    let r = install(&["acme.app", "--venv", "venv", "--dry-run"]);
    assert_eq!(names(&r), ["acme.app 1.0.0", "acme.demo 1.0.0"]);
    assert!(r["command"].as_str().unwrap().contains("pip install"));
    assert!(!out.path().join("venv").exists());

    // Into a virtualenv, created on the fly. Needs uv, and PyPI for
    // ansible-core and jmespath.
    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        return;
    }
    let r = install(&["acme.app", "--venv", "venv"]);
    assert_eq!(r["installer"], "uv");
    assert_eq!(names(&r), ["acme.app 1.0.0", "acme.demo 1.0.0"]);
    let py = out.path().join("venv/bin/python");
    let check = std::process::Command::new(&py)
        .args([
            "-c",
            "import ansible_collections.acme.app, ansible_collections.acme.demo, jmespath, ansible",
        ])
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", common::stderr(&check));

    // Again: uv sees the same versions and leaves them alone.
    let r = install(&["acme.app", "--venv", "venv"]);
    assert_eq!(names(&r), ["acme.app 1.0.0", "acme.demo 1.0.0"]);
}

/// `-r requirements.yml` and `-e DIR`: a requirements file in the
/// ansible-galaxy format, and an editable checkout whose dependency comes
/// from the registry.
#[test]
fn collection_install_requirements_and_editable() {
    let reg = registry_or_skip!();
    let home = tempfile::tempdir().unwrap();
    let registry = format!("{reg}/{}", unique("reqs"));
    let demo = project("collection");
    ok(apkg(home.path())
        .args(["publish", "--runtime", "host", "--insecure", "--registry"])
        .arg(&registry)
        .arg("--path")
        .arg(demo.path())
        .output()
        .unwrap());
    let out = tempfile::tempdir().unwrap();
    let install = |args: &[&str]| -> serde_json::Value {
        let o = ok(apkg(home.path())
            .env("APKG_CACHE_DIR", home.path().join("cache"))
            .env_remove("VIRTUAL_ENV")
            .args(["--json", "install", "--insecure", "--registry"])
            .arg(&registry)
            .args(args)
            .current_dir(out.path())
            .output()
            .unwrap());
        serde_json::from_str(&stdout(&o)).unwrap()
    };

    std::fs::write(
        out.path().join("requirements.yml"),
        "collections:\n  - name: acme.demo\n    version: \">=1.0.0,<2.0.0\"\nroles:\n  - name: some.role\n",
    )
    .unwrap();
    let r = install(&["-r", "requirements.yml", "-p", "cols"]);
    assert_eq!(r["items"][0]["name"], "acme.demo");
    assert_eq!(r["items"][0]["version"], "1.0.0");
    assert!(r["warnings"][0].as_str().unwrap().contains("roles"));
    assert!(
        out.path()
            .join("cols/ansible_collections/acme/demo/plugins/modules/ping.py")
            .is_file()
    );

    // Editable into -p: a link to the checkout; acme.demo is unpacked.
    let app = project("collection-app");
    let checkout = app.path().canonicalize().unwrap();
    let r = install(&["-e", checkout.to_str().unwrap(), "-p", "cols"]);
    assert_eq!(r["items"][0]["action"], "linked (editable)");
    assert_eq!(r["items"][1]["action"], "already installed");
    let link = out.path().join("cols/ansible_collections/acme/app");
    assert_eq!(std::fs::read_link(&link).unwrap(), checkout);

    if apkg::runner::which("uv").is_none() || std::env::var_os("APKG_TEST_NO_PYPI").is_some() {
        return;
    }
    // Editable into a venv: Python sees the live checkout.
    let r = install(&["-e", checkout.to_str().unwrap(), "--venv", "venv"]);
    assert_eq!(r["items"][0]["name"], "acme.app");
    assert_eq!(r["items"][1]["name"], "acme.demo");
    std::fs::write(
        checkout.join("plugins/modules/hello.py"),
        "print('edited')\n",
    )
    .unwrap();
    let py = out.path().join("venv/bin/python");
    let check = std::process::Command::new(&py)
        .args([
            "-c",
            "import pathlib, ansible_collections.acme.app as a, ansible_collections.acme.demo; \
             p = pathlib.Path(list(a.__path__)[0], 'plugins/modules/hello.py'); \
             assert 'edited' in p.read_text(), p",
        ])
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", common::stderr(&check));
}
