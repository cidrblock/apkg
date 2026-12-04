use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use base64::Engine;
use sha2::{Digest, Sha256};

use super::{Entry, collection, collection_with};
use crate::install::pyreqs::{self, PythonRequirements};
use crate::install::wheel::{self, Source, distribution_name};

fn source() -> Source {
    Source {
        reference: "reg/collections/acme/demo:1.0.0".into(),
        digest: "sha256:abc".into(),
    }
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, (Vec<u8>, Option<u32>)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();
        out.insert(f.name().to_owned(), (data, f.unix_mode()));
    }
    out
}

#[test]
fn names() {
    assert_eq!(
        distribution_name("acme", "demo"),
        "ansible-collection-acme-demo"
    );
    assert_eq!(
        distribution_name("my_ns", "net__tools"),
        "ansible-collection-my-ns-net-tools"
    );
}

#[test]
fn wheel_layout_and_metadata() {
    let archive = collection_with(
        "1.2.0-beta.1",
        &[
            Entry::File("meta/runtime.yml", "requires_ansible: '>= 2.15.0'\n", 0o644),
            Entry::File("requirements.txt", "jmespath>=1.0\n", 0o644),
        ],
    );
    let python = pyreqs::extract(&archive);
    let mut warnings = Vec::new();
    let w = wheel::build(&archive, &python, &source(), &mut warnings).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(w.name, "ansible-collection-acme-demo");
    assert_eq!(w.version, "1.2.0b1");
    assert_eq!(
        w.file_name,
        "ansible_collection_acme_demo-1.2.0b1-py3-none-any.whl"
    );
    assert_eq!(w.requires, ["ansible-core>=2.15.0", "jmespath>=1.0"]);

    let files = unzip(&w.bytes);
    let di = "ansible_collection_acme_demo-1.2.0b1.dist-info";
    let module = "ansible_collections/acme/demo/plugins/modules/ping.py";
    assert_eq!(files[module].0, b"print('pong')\n");
    assert_eq!(files[module].1.map(|m| m & 0o777), Some(0o755));
    assert!(files.contains_key("ansible_collections/acme/demo/MANIFEST.json"));
    // Collection dependencies are not Requires-Dist (no PyPI lookups).
    let metadata = String::from_utf8(files[&format!("{di}/METADATA")].0.clone()).unwrap();
    assert!(metadata.contains("Name: ansible-collection-acme-demo\n"));
    assert!(metadata.contains("Version: 1.2.0b1\n"));
    assert!(
        metadata.contains("Summary: Test collection\n"),
        "{metadata}"
    );
    assert!(metadata.contains("Requires-Dist: ansible-core>=2.15.0\n"));
    assert!(metadata.contains("Requires-Dist: jmespath>=1.0\n"));
    assert!(!metadata.contains("ansible.utils"), "{metadata}");
    assert!(metadata.contains("Project-URL: Repository, https://example.invalid/r\n"));
    assert!(metadata.ends_with("# Demo\n"));
    let wheel_file = String::from_utf8(files[&format!("{di}/WHEEL")].0.clone()).unwrap();
    assert!(wheel_file.contains("Root-Is-Purelib: true"));
    assert!(wheel_file.contains("Tag: py3-none-any"));
    let provenance: serde_json::Value =
        serde_json::from_slice(&files[&format!("{di}/apkg.json")].0).unwrap();
    assert_eq!(provenance["digest"], "sha256:abc");
}

#[test]
fn record_matches_contents() {
    let archive = collection("1.0.0");
    let w = wheel::build(
        &archive,
        &PythonRequirements::default(),
        &source(),
        &mut vec![],
    )
    .unwrap();
    let files = unzip(&w.bytes);
    let di = "ansible_collection_acme_demo-1.0.0.dist-info";
    let record = String::from_utf8(files[&format!("{di}/RECORD")].0.clone()).unwrap();
    let mut listed = 0;
    for line in record.lines() {
        let parts: Vec<&str> = line.split(',').collect();
        let [path, hash, size] = parts.as_slice() else {
            panic!("bad RECORD line {line}");
        };
        listed += 1;
        if path.ends_with("/RECORD") {
            assert!(hash.is_empty() && size.is_empty());
            continue;
        }
        let data = &files[*path].0;
        let want = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(data));
        assert_eq!(*hash, format!("sha256={want}"), "{path}");
        assert_eq!(size.parse::<usize>().unwrap(), data.len(), "{path}");
    }
    assert_eq!(listed, files.len(), "every file is in RECORD");
}

#[test]
fn deterministic_and_lenient() {
    let archive = collection_with(
        "1.0.0",
        &[Entry::File(
            "meta/runtime.yml",
            "requires_ansible: 'any'\n",
            0o644,
        )],
    );
    let py = PythonRequirements::default();
    let mut warnings = Vec::new();
    let a = wheel::build(&archive, &py, &source(), &mut warnings).unwrap();
    let b = wheel::build(&archive, &py, &source(), &mut Vec::new()).unwrap();
    assert_eq!(a.bytes, b.bytes, "same input, same wheel");
    assert!(a.requires.is_empty());
    assert_eq!(warnings.len(), 1, "bad requires_ansible is reported");

    let bad = collection("1.0.0-snapshot");
    assert!(wheel::build(&bad, &py, &source(), &mut Vec::new()).is_err());
}

#[test]
fn editable_wheel() {
    let mut archive = collection("1.2.0");
    archive.files.clear();
    let py = PythonRequirements {
        requires: vec!["jmespath".into()],
        ..PythonRequirements::default()
    };
    let w = wheel::build_editable(&archive, &py, &source(), "/w/src", &mut Vec::new()).unwrap();
    assert_eq!(w.version, "1.2.0+editable");
    assert_eq!(
        w.file_name,
        "ansible_collection_acme_demo-1.2.0+editable-py3-none-any.whl"
    );
    let files = unzip(&w.bytes);
    let pth = &files["ansible_collection_acme_demo.pth"].0;
    assert_eq!(pth.as_slice(), b"/w/src\n");
    assert!(
        !files.keys().any(|k| k.starts_with("ansible_collections/")),
        "no collection files: {:?}",
        files.keys()
    );
    let meta = String::from_utf8(
        files["ansible_collection_acme_demo-1.2.0+editable.dist-info/METADATA"]
            .0
            .clone(),
    )
    .unwrap();
    assert!(meta.contains("Version: 1.2.0+editable"), "{meta}");
    assert!(meta.contains("Requires-Dist: jmespath"), "{meta}");

    let local = wheel::build_editable(
        &collection("1.0.0+b7"),
        &py,
        &source(),
        "/w",
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(local.version, "1.0.0+b7.editable");
    assert!(
        wheel::build_editable(&archive, &py, &source(), "/a\nimport os", &mut Vec::new()).is_err()
    );
}
