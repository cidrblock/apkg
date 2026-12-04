use super::*;
use crate::catalog::{AnsibleInfo, EeCatalog};
use crate::config::CatalogMode;
use crate::platform::Platform;

fn cfg() -> Config {
    Config::default()
}

#[test]
fn target_defaults_to_directory_name_and_localhost() {
    let t = Target::resolve(&cfg(), Path::new("/src/My Network EE"), None, None).unwrap();
    assert_eq!(t.name, "my-network-ee");
    assert_eq!(t.tag, "latest");
    assert_eq!(t.repo, "ee/my-network-ee");
    assert_eq!(t.image, "localhost/ee/my-network-ee:latest");
}

#[test]
fn target_uses_config_registry_and_flag_tag() {
    let mut c = cfg();
    c.ee.name = Some("net".into());
    c.ee.version = Some("1.0".into());
    c.registry.ee_path = "platform-ee/{name}".into();
    let r = Registry::parse("registry.internal/team", false).unwrap();
    let t = Target::resolve(&c, Path::new("/x"), Some(&r), None).unwrap();
    assert_eq!(t.image, "registry.internal/team/platform-ee/net:1.0");
    assert_eq!(t.repo, "platform-ee/net");
    let t = Target::resolve(&c, Path::new("/x"), Some(&r), Some("2.0+git")).unwrap();
    assert_eq!(t.tag, "2.0_git");
}

#[test]
fn create_args_match_design() {
    assert_eq!(
        create_args("execution-environment.yml").join(" "),
        "create --file execution-environment.yml --context .apkg-out/context \
         --output-filename Containerfile"
    );
}

fn target() -> Target {
    Target {
        name: "net".into(),
        tag: "1.0".into(),
        repo: "ee/net".into(),
        image: "r.io/ee/net:1.0".into(),
    }
}

#[test]
fn build_command_carries_annotations_as_labels_too() {
    let ee = EeConfig {
        description: Some("Network EE".into()),
        maintainers: vec!["a@x.io".into(), "b@x.io".into()],
        ..Default::default()
    };
    let base = BTreeMap::from([("team".to_string(), "net".to_string())]);
    let ann = build_annotations(&ee, &target(), &base);
    assert_eq!(ann["org.opencontainers.image.title"], "net");
    assert_eq!(ann["org.opencontainers.image.authors"], "a@x.io, b@x.io");
    assert_eq!(ann["team"], "net");

    let spec = build_command(
        Path::new("/p"),
        &target().image,
        None,
        &BTreeMap::from([("k".into(), "v w".into())]),
    );
    assert_eq!(
        spec.display(),
        "podman build --format oci -f .apkg-out/context/Containerfile -t r.io/ee/net:1.0 \
         --annotation 'k=v w' --label 'k=v w' .apkg-out/context"
    );
    assert_eq!(spec.cwd.as_deref(), Some(Path::new("/p")));
}

#[test]
fn introspect_command_is_isolated() {
    let facts = HostFacts {
        linux: true,
        selinux_enforcing: true,
        rootless: true,
    };
    let spec = introspect_command("img:1", Path::new("/tmp/s.py"), facts, false, None);
    assert_eq!(
        spec.display(),
        "podman run --rm --pull=never --network=none --entrypoint python3 \
         -v /tmp/s.py:/tmp/apkg-introspect.py:ro,Z img:1 /tmp/apkg-introspect.py"
    );
    let spec = introspect_command(
        "img:1",
        Path::new("/s.py"),
        HostFacts::default(),
        true,
        None,
    );
    assert!(spec.args.contains(&"--pull=missing".to_string()));
    assert!(
        spec.args
            .contains(&"/s.py:/tmp/apkg-introspect.py:ro".to_string())
    );
}

#[test]
fn push_command_forms() {
    assert_eq!(
        push_command("r/x:1", false).display(),
        "podman push --format oci r/x:1"
    );
    assert_eq!(
        push_command("r/x:1", true).display(),
        "podman push --format oci --tls-verify=false r/x:1"
    );
}

#[test]
fn catalog_referrer_shape() {
    let catalog = EeCatalog {
        schema_version: "1.0".into(),
        ansible: AnsibleInfo {
            core_version: "2.18.1".into(),
            collections: vec![],
        },
        ..Default::default()
    };
    let subject = crate::oci::Pushed::new(
        "r",
        "ee/net",
        Some("1"),
        crate::oci::MANIFEST_MEDIA_TYPE,
        b"{}",
    )
    .descriptor();
    let ee = EeConfig::default();
    let a = catalog_referrer(&catalog, &ee, subject.clone(), "2026-12-04T00:00:00Z").unwrap();
    assert_eq!(
        a.artifact_type.as_deref(),
        Some(ee.catalog_artifact_type.as_str())
    );
    assert_eq!(a.subject.as_ref().unwrap().digest, subject.digest);
    assert_eq!(a.config.descriptor.media_type, crate::oci::EMPTY_MEDIA_TYPE);
    let parsed: EeCatalog = serde_json::from_slice(&a.layers[0].data).unwrap();
    assert_eq!(parsed, catalog);
    let (_, bytes) = a.manifest().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["subject"]["digest"], subject.digest);
}

#[test]
fn catalog_modes() {
    assert!(CatalogMode::Both.annotations() && CatalogMode::Both.referrer());
    assert!(!CatalogMode::Referrer.annotations() && CatalogMode::Referrer.referrer());
    assert!(CatalogMode::Annotations.annotations() && !CatalogMode::Annotations.referrer());
    assert!(!CatalogMode::None.annotations() && !CatalogMode::None.referrer());
}

fn arm64() -> Platform {
    "linux/arm64".parse().unwrap()
}

#[test]
fn platform_tags_and_images() {
    let t = target();
    assert_eq!(t.platform_tag(&arm64()), "1.0-arm64");
    assert_eq!(t.image_with_tag("1.0-arm64"), "r.io/ee/net:1.0-arm64");
    let mut ported = target();
    ported.image = "localhost:5000/ee/net:1.0".into();
    assert_eq!(ported.image_with_tag("x"), "localhost:5000/ee/net:x");
}

#[test]
fn plan_is_native_without_platforms() {
    let t = target();
    let native = pipeline::plan(&t, &[]);
    assert_eq!(native, vec![(None, t.image.clone(), "1.0".to_string())]);
    let amd: Platform = "linux/amd64".parse().unwrap();
    let multi = pipeline::plan(&t, &[amd.clone(), arm64()]);
    assert_eq!(
        multi,
        vec![
            (
                Some(amd),
                "r.io/ee/net:1.0-amd64".to_string(),
                "1.0-amd64".to_string()
            ),
            (
                Some(arm64()),
                "r.io/ee/net:1.0-arm64".to_string(),
                "1.0-arm64".to_string()
            ),
        ]
    );
}

#[test]
fn platform_commands() {
    let spec = build_command(
        Path::new("/p"),
        "r/x:1-arm64",
        Some(&arm64()),
        &BTreeMap::new(),
    );
    assert_eq!(
        spec.display(),
        "podman build --format oci --platform linux/arm64 -f .apkg-out/context/Containerfile \
         -t r/x:1-arm64 .apkg-out/context"
    );
    let spec = introspect_command(
        "r/x:1-arm64",
        Path::new("/s.py"),
        HostFacts::default(),
        false,
        Some(&arm64()),
    );
    assert_eq!(
        spec.display(),
        "podman run --rm --pull=never --platform linux/arm64 --network=none --entrypoint python3 \
         -v /s.py:/tmp/apkg-introspect.py:ro r/x:1-arm64 /tmp/apkg-introspect.py"
    );
}

fn catalog(core: &str) -> EeCatalog {
    EeCatalog {
        schema_version: "1.0".into(),
        ansible: AnsibleInfo {
            core_version: core.into(),
            collections: vec![],
        },
        ..Default::default()
    }
}

#[test]
fn index_annotations_list_platforms_and_summary() {
    let ee = EeConfig::default();
    let amd: Platform = "linux/amd64".parse().unwrap();
    let base = BTreeMap::new();
    let a = index_annotations(&ee, &target(), &base, &[amd.clone(), arm64()], None);
    assert_eq!(a["io.ansible.ee.platforms"], "linux/amd64,linux/arm64");
    assert_eq!(a["org.opencontainers.image.version"], "1.0");
    assert!(!a.keys().any(|k| k.contains("core")), "{a:?}");
    let c = catalog("2.18.1");
    let a = index_annotations(&ee, &target(), &base, &[amd], Some(&c));
    assert!(a.values().any(|v| v == "2.18.1"), "{a:?}");
}

#[test]
fn index_referrer_has_a_layer_per_platform() {
    let ee = EeConfig::default();
    let amd: Platform = "linux/amd64".parse().unwrap();
    let subject = crate::oci::Pushed::new(
        "r",
        "ee/net",
        Some("1"),
        crate::oci::INDEX_MEDIA_TYPE,
        b"{}",
    )
    .descriptor();
    let catalogs = vec![(amd, catalog("2.18.1")), (arm64(), catalog("2.18.2"))];
    let a =
        index_catalog_referrer(&catalogs, &ee, subject.clone(), "2026-12-04T00:00:00Z").unwrap();
    assert_eq!(a.layers.len(), 2);
    let ann = a.layers[1].descriptor.annotations.as_ref().unwrap();
    assert_eq!(ann["org.opencontainers.image.title"], "catalog-arm64.json");
    assert_eq!(ann["io.ansible.ee.platform"], "linux/arm64");
    let parsed: EeCatalog = serde_json::from_slice(&a.layers[1].data).unwrap();
    assert_eq!(parsed.ansible.core_version, "2.18.2");
    assert_eq!(a.subject.unwrap().media_type, crate::oci::INDEX_MEDIA_TYPE);
}
