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
