use super::{Entry, collection, collection_with, manifest, tarball};
use crate::install::archive::{Archive, clean_path};
use crate::install::cache::{self, Cache};

#[test]
fn paths_are_checked() {
    assert_eq!(clean_path("./a//b/./c.py").unwrap(), "a/b/c.py");
    assert!(clean_path("../etc/passwd").is_err());
    assert!(clean_path("a/../../x").is_err());
    assert!(clean_path("/etc/passwd").is_err());
    assert!(clean_path("./").is_err());

    let m = manifest("acme", "demo", "1.0.0");
    for evil in ["../escape.txt", "/abs.txt", "a/../../b"] {
        let t = tarball(&[
            Entry::File("MANIFEST.json", &m, 0o644),
            Entry::File(evil, "x", 0o644),
        ]);
        assert!(Archive::from_bytes(&t).is_err(), "{evil}");
    }
}

#[test]
fn reads_collection_and_links() {
    let a = collection_with(
        "1.0.0",
        &[
            Entry::Symlink("docs/ping.py", "../plugins/modules/ping.py"),
            Entry::Symlink("outside", "../../etc/passwd"),
            Entry::Symlink("abs", "/etc/passwd"),
            Entry::Symlink("dir-link", "plugins"),
        ],
    );
    assert_eq!(a.fqcn(), "acme.demo");
    assert_eq!(a.info.version, "1.0.0");
    assert_eq!(a.files["plugins/modules/ping.py"].mode, 0o755);
    // A link to a file in the archive becomes a copy.
    assert_eq!(a.files["docs/ping.py"].data, b"print('pong')\n");
    let mut skipped = a.skipped.clone();
    skipped.sort();
    assert_eq!(skipped, ["abs", "dir-link", "outside"]);
}

#[test]
fn rejects_non_collections() {
    let no_manifest = tarball(&[Entry::File("README.md", "x", 0o644)]);
    let err = Archive::from_bytes(&no_manifest).unwrap_err().to_string();
    assert!(err.contains("MANIFEST.json"), "{err}");
    let bad_manifest = tarball(&[Entry::File("MANIFEST.json", "{}", 0o644)]);
    assert!(Archive::from_bytes(&bad_manifest).is_err());
    assert!(Archive::from_bytes(b"not a tarball").is_err());
    assert_eq!(collection("1.0.0").text("README.md").unwrap(), "# Demo\n");
}

#[test]
fn cache_verifies_content() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache {
        root: dir.path().to_path_buf(),
    };
    let data = b"collection bytes";
    let digest = crate::oci::sha256_digest(data);
    assert!(cache.get_blob(&digest).unwrap().is_none());
    assert!(
        cache.put_blob(&digest, b"other bytes").is_err(),
        "mismatch refused"
    );
    let path = cache.put_blob(&digest, data).unwrap();
    assert_eq!(cache.get_blob(&digest).unwrap().unwrap(), data);

    // A corrupted entry is dropped, not returned.
    std::fs::write(&path, b"tampered").unwrap();
    assert!(cache.get_blob(&digest).unwrap().is_none());
    assert!(!path.exists());

    assert!(cache.blob_path("md5:abc").is_err());
    assert!(cache.blob_path("sha256:../../etc").is_err());
    assert!(cache::verify(&digest, data).is_ok());
}
