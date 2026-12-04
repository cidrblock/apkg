use super::*;

#[test]
fn digest_and_empty_config() {
    assert_eq!(
        sha256_digest(b""),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let e = Blob::empty();
    assert_eq!(e.descriptor.media_type, EMPTY_MEDIA_TYPE);
    assert_eq!(e.descriptor.size, 2);
    assert_eq!(
        e.descriptor.digest,
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
    );
}

#[test]
fn artifact_manifest_shape() {
    let a = Artifact {
        artifact_type: Some("application/x-test".into()),
        config: Blob::empty(),
        layers: vec![
            Blob::new(b"hello".to_vec(), "text/plain").with_annotations(
                [(
                    "org.opencontainers.image.title".to_string(),
                    "h.txt".to_string(),
                )]
                .into(),
            ),
        ],
        annotations: [("k".to_string(), "v".to_string())].into(),
        subject: None,
    };
    let (m, bytes) = a.manifest().unwrap();
    assert_eq!(m.layers.len(), 1);
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["schemaVersion"], 2);
    assert_eq!(v["mediaType"], MANIFEST_MEDIA_TYPE);
    assert_eq!(v["artifactType"], "application/x-test");
    assert_eq!(v["annotations"]["k"], "v");
    assert_eq!(v["layers"][0]["size"], 5);
    assert!(v.get("subject").is_none());
}

#[test]
fn pushed_reference_forms() {
    let p = Pushed::new("r:5000", "ns/x", Some("1.0"), MANIFEST_MEDIA_TYPE, b"{}");
    assert_eq!(p.reference, "r:5000/ns/x:1.0");
    let p = Pushed::new("r:5000", "ns/x", None, MANIFEST_MEDIA_TYPE, b"{}");
    assert_eq!(p.reference, format!("r:5000/ns/x@{}", p.digest));
    assert_eq!(p.descriptor().size, 2);
}

#[test]
fn annotate_preserves_fields() {
    let raw = br#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{"mediaType":"a","digest":"sha256:0","size":1},"layers":[],"annotations":{"old":"1"},"x-extra":true}"#;
    let out = annotate_raw_manifest(raw, &[("new".to_string(), "2".to_string())].into()).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["annotations"]["old"], "1");
    assert_eq!(v["annotations"]["new"], "2");
    assert_eq!(v["x-extra"], true);

    let docker = br#"{"schemaVersion":2,"mediaType":"application/vnd.docker.distribution.manifest.v2+json","config":{},"layers":[]}"#;
    assert!(annotate_raw_manifest(docker, &BTreeMap::new()).is_err());
    assert!(annotate_raw_manifest(b"[]", &BTreeMap::new()).is_err());
}

#[test]
fn referrers_index_merge() {
    assert_eq!(referrers_tag("sha256:abc"), "sha256-abc");
    let a = Artifact {
        artifact_type: Some("t".into()),
        config: Blob::empty(),
        layers: vec![],
        annotations: BTreeMap::new(),
        subject: None,
    };
    let p1 = Pushed::new("r", "x", None, MANIFEST_MEDIA_TYPE, b"1");
    let p2 = Pushed::new("r", "x", None, MANIFEST_MEDIA_TYPE, b"2");
    let idx = merge_referrers_index(None, referrer_entry(&a, &p1));
    let idx = merge_referrers_index(Some(idx), referrer_entry(&a, &p2));
    let idx = merge_referrers_index(Some(idx), referrer_entry(&a, &p1));
    assert_eq!(idx.manifests.len(), 2);
    assert_eq!(idx.media_type.as_deref(), Some(INDEX_MEDIA_TYPE));
    assert_eq!(idx.manifests[0].artifact_type.as_deref(), Some("t"));
}
