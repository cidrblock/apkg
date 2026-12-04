use super::*;

pub(crate) fn make_tarball(manifest: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let mut add = |name: &str, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        builder.append_data(&mut h, name, data).unwrap();
    };
    add("MANIFEST.json", manifest.as_bytes());
    for (n, d) in files {
        add(n, d.as_bytes());
    }
    builder.into_inner().unwrap().finish().unwrap()
}

const MANIFEST: &str = r#"{"collection_info":{"namespace":"acme","name":"net","version":"1.2.3+b1",
 "authors":["Jane <j@x.io>","Bob"],"readme":"README.md","tags":["networking","cloud"],
 "description":"Net stuff","license":["MIT","GPL-3.0-or-later"],"license_file":null,
 "dependencies":{"ansible.utils":">=2.0.0"},"repository":"https://git.example/net",
 "documentation":null,"homepage":"https://acme.example","issues":null},
 "file_manifest_file":{"name":"FILES.json"},"format":1}"#;

fn sample() -> Tarball {
    let bytes = make_tarball(
        MANIFEST,
        &[
            ("FILES.json", "{}"),
            ("README.md", "# Net"),
            ("plugins/README.md", "nested"),
        ],
    );
    Tarball::from_bytes(Path::new("/o/acme-net-1.2.3+b1.tar.gz"), bytes).unwrap()
}

#[test]
fn reads_manifest_and_readme() {
    let t = sample();
    assert_eq!(t.info.namespace, "acme");
    assert_eq!(t.info.dependencies["ansible.utils"], ">=2.0.0");
    assert_eq!(t.readme.as_deref(), Some(b"# Net".as_slice()));
    assert_eq!(t.file_count, 4);
    assert_eq!(t.tag(), "1.2.3_b1");
    let c = t.catalog("2026-12-04T00:00:00Z");
    assert_eq!(c.kind, "collection");
    assert!(c.sha256.starts_with("sha256:"));
}

#[test]
fn rejects_bad_tarballs() {
    let p = Path::new("x.tar.gz");
    assert!(Tarball::from_bytes(p, b"not gzip".to_vec()).is_err());
    let no_manifest = {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_cksum();
        b.append_data(&mut h, "a", b"x".as_slice()).unwrap();
        b.into_inner().unwrap().finish().unwrap()
    };
    let err = Tarball::from_bytes(p, no_manifest).unwrap_err().to_string();
    assert!(err.contains("MANIFEST.json"), "{err}");
    assert!(Tarball::from_bytes(p, make_tarball("{}", &[])).is_err());
}

#[test]
fn annotations_follow_design() {
    let t = sample();
    let a = annotations(&t.info, &CollectionConfig::default());
    assert_eq!(a["org.opencontainers.image.title"], "acme.net");
    assert_eq!(a["org.opencontainers.image.version"], "1.2.3+b1");
    assert_eq!(a["org.opencontainers.image.authors"], "Jane <j@x.io>, Bob");
    assert_eq!(
        a["org.opencontainers.image.licenses"],
        "MIT OR GPL-3.0-or-later"
    );
    assert_eq!(
        a["org.opencontainers.image.source"],
        "https://git.example/net"
    );
    assert_eq!(a["io.ansible.collection.tags"], "networking,cloud");
    assert_eq!(
        a["io.ansible.collection.dependencies"],
        r#"{"ansible.utils":">=2.0.0"}"#
    );
    assert!(!a.contains_key("org.opencontainers.image.documentation"));
    assert!(!a.contains_key("io.ansible.collection.issues"));
}

#[test]
fn artifact_layout() {
    let t = sample();
    let cfg = CollectionConfig::default();
    let extra = BTreeMap::from([
        (
            "org.opencontainers.image.title".to_string(),
            "overridden".to_string(),
        ),
        ("team".to_string(), "net".to_string()),
    ]);
    let a = artifact(&t, &cfg, &extra);
    assert_eq!(
        a.artifact_type.as_deref(),
        Some("application/vnd.ansible.collection")
    );
    assert_eq!(a.config.descriptor.media_type, cfg.config_media_type);
    assert_eq!(a.config.data, t.manifest_json);
    assert_eq!(a.layers.len(), 2);
    assert_eq!(a.layers[0].descriptor.media_type, cfg.layer_media_type);
    assert_eq!(
        a.layers[0].descriptor.annotations.as_ref().unwrap()["org.opencontainers.image.title"],
        "acme-net-1.2.3+b1.tar.gz"
    );
    assert_eq!(a.layers[1].descriptor.media_type, "text/markdown");
    assert_eq!(a.annotations["org.opencontainers.image.title"], "acme.net");
    assert_eq!(a.annotations["team"], "net");

    let no_readme = CollectionConfig {
        include_readme: false,
        ..cfg
    };
    assert_eq!(artifact(&t, &no_readme, &BTreeMap::new()).layers.len(), 1);
}
