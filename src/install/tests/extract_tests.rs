use super::collection;
use crate::install::extract::{self, Outcome};

#[test]
fn installs_replaces_and_skips() {
    let dir = tempfile::tempdir().unwrap();
    let dest = extract::destination(dir.path(), "acme", "demo");
    assert!(dest.ends_with("ansible_collections/acme/demo"));

    let v1 = collection("1.0.0");
    assert_eq!(
        extract::install(&v1, &dest, false).unwrap(),
        Outcome::Installed
    );
    assert_eq!(extract::installed_version(&dest).as_deref(), Some("1.0.0"));
    assert!(dest.join("plugins/modules/ping.py").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dest.join("plugins/modules/ping.py")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o755);
    }

    std::fs::write(dest.join("stale.txt"), "old").unwrap();
    assert_eq!(
        extract::install(&v1, &dest, false).unwrap(),
        Outcome::Unchanged
    );
    assert!(dest.join("stale.txt").exists(), "same version left alone");

    let v2 = collection("2.0.0");
    assert_eq!(
        extract::install(&v2, &dest, false).unwrap(),
        Outcome::Replaced("1.0.0".into())
    );
    assert!(
        !dest.join("stale.txt").exists(),
        "old tree replaced, not merged"
    );
    assert_eq!(extract::installed_version(&dest).as_deref(), Some("2.0.0"));

    assert_eq!(
        extract::install(&v2, &dest, true).unwrap(),
        Outcome::Replaced("2.0.0".into()),
        "--force reinstalls"
    );
    // No staging directories left behind.
    let leftovers: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".apkg-"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn refuses_to_overwrite_a_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let dest = extract::destination(dir.path(), "acme", "demo");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("galaxy.yml"), "namespace: acme\n").unwrap();
    let err = extract::install(&collection("1.0.0"), &dest, false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("--force"), "{err}");
    assert!(dest.join("galaxy.yml").exists());
    assert_eq!(
        extract::install(&collection("1.0.0"), &dest, true).unwrap(),
        Outcome::Installed
    );
}
