//! Runs the embedded introspection script with the host's `python3` and
//! parses it with the same code apkg uses for EEs.

use std::process::Command;

#[test]
fn embedded_script_output_parses() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("introspect.py");
    std::fs::write(&script, apkg::catalog::INTROSPECT_PY).unwrap();
    let Ok(out) = Command::new("python3").arg(&script).output() else {
        eprintln!("python3 not available; skipping");
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = format!("banner noise\n{}", String::from_utf8_lossy(&out.stdout));
    let catalog = apkg::catalog::parse_introspection(&stdout).unwrap();
    assert_eq!(catalog.schema_version, "1.0");
    assert!(catalog.python.version.starts_with('3'));
    assert!(catalog.collected_at.ends_with('Z'));
}

#[test]
fn collections_are_discovered_from_manifest_files() {
    let dir = tempfile::tempdir().unwrap();
    let coll = dir.path().join("ansible_collections/acme/demo");
    std::fs::create_dir_all(&coll).unwrap();
    std::fs::write(
        coll.join("MANIFEST.json"),
        r#"{"collection_info":{"namespace":"acme","name":"demo","version":"1.2.3"}}"#,
    )
    .unwrap();
    let script = dir.path().join("introspect.py");
    std::fs::write(&script, apkg::catalog::INTROSPECT_PY).unwrap();
    let Ok(out) = Command::new("python3")
        .arg(&script)
        .env("ANSIBLE_COLLECTIONS_PATH", dir.path())
        .output()
    else {
        eprintln!("python3 not available; skipping");
        return;
    };
    let catalog =
        apkg::catalog::parse_introspection(&String::from_utf8_lossy(&out.stdout)).unwrap();
    let found = catalog
        .ansible
        .collections
        .iter()
        .find(|c| c.namespace == "acme" && c.name == "demo")
        .expect("acme.demo discovered");
    assert_eq!(found.version, "1.2.3");
}
