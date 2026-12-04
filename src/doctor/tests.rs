use super::*;

#[test]
fn subid_parsing() {
    let text = "alice:100000:65536\nbob:165536:0\n1000:200000:65536\n# junk\n";
    assert!(has_subid(text, "alice", None));
    assert!(
        !has_subid(text, "bob", None),
        "zero-length range does not count"
    );
    assert!(!has_subid(text, "carol", None));
    assert!(has_subid(text, "carol", Some("1000")), "uid entries count");
    assert!(!has_subid("", "", None));
}

#[test]
fn report_rendering_and_failure() {
    let mut r = DoctorReport::default();
    r.checks
        .push(Check::new("podman", Status::Ok, "podman version 5.2.0"));
    r.checks.push(Check::new("auth", Status::Warn, "anonymous"));
    assert!(!r.failed());
    r.checks
        .push(Check::new("registry", Status::Fail, "unreachable"));
    assert!(r.failed());
    let text = r.to_string();
    assert!(text.contains("[ok  ] podman"), "{text}");
    assert!(text.contains("[FAIL] registry"), "{text}");
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["checks"][1]["status"], "warn");
}

#[tokio::test]
async fn no_registry_is_a_warning() {
    let checks = registry_checks(None).await;
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].status, Status::Warn);
}

#[tokio::test]
async fn unreachable_registry_fails() {
    // Port 9 (discard) on loopback refuses connections.
    let r = Registry::parse("http://127.0.0.1:9", false).unwrap();
    let checks = registry_checks(Some(&r)).await;
    assert_eq!(checks.last().unwrap().status, Status::Fail);
}

#[test]
fn emulation_checks() {
    let amd: Platform = "linux/amd64".parse().unwrap();
    let arm: Platform = "linux/arm64".parse().unwrap();
    let both = [amd.clone(), arm.clone()];
    assert!(emulation_check(&[], &amd, true, &[]).is_none());
    let c = emulation_check(std::slice::from_ref(&amd), &amd, true, &[]).unwrap();
    assert_eq!(c.status, Status::Ok);
    let c = emulation_check(&both, &amd, true, &[]).unwrap();
    assert_eq!(c.status, Status::Warn);
    assert!(c.detail.contains("linux/arm64"), "{}", c.detail);
    let c = emulation_check(&both, &amd, true, &["qemu-aarch64".into()]).unwrap();
    assert_eq!(c.status, Status::Ok);
    let c = emulation_check(&both, &arm, true, &["qemu-x86_64".into()]).unwrap();
    assert_eq!(c.status, Status::Ok);
    let c = emulation_check(&both, &arm, false, &[]).unwrap();
    assert_eq!(c.status, Status::Ok);
}
