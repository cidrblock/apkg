use crate::install::target::{RefTag, Target};
use crate::install::version::{VersionSpec, select_tag, tag_version, to_pep440};

#[test]
fn collection_targets() {
    assert_eq!(
        Target::parse("cisco.ios").unwrap(),
        Target::Collection {
            namespace: "cisco".into(),
            name: "ios".into(),
            spec: VersionSpec::Latest
        }
    );
    let exact = VersionSpec::Exact(semver::Version::new(1, 2, 0));
    for raw in ["cisco.ios:1.2.0", "cisco.ios==1.2.0", "cisco.ios:==1.2.0"] {
        match Target::parse(raw).unwrap() {
            Target::Collection { spec, .. } => assert_eq!(spec, exact, "{raw}"),
            other => panic!("{raw}: {other:?}"),
        }
    }
    assert!(matches!(
        Target::parse("cisco.ios:>=1.0,<2").unwrap(),
        Target::Collection {
            spec: VersionSpec::Range(_),
            ..
        }
    ));
    for bad in [
        "cisco",
        "Cisco.IOS",
        "a.b.c",
        "cisco.ios:!=1.0",
        "cisco.ios:x.y",
    ] {
        assert!(Target::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn ee_targets() {
    assert_eq!(
        Target::parse("ee:net").unwrap(),
        Target::Ee {
            name: "net".into(),
            tag: "latest".into()
        }
    );
    assert_eq!(Target::parse("ee:net:1.0").unwrap().label(), "ee:net:1.0");
    assert!(Target::parse("ee:").is_err());
    assert!(Target::parse("ee:a/b").is_err());
}

#[test]
fn reference_targets() {
    assert_eq!(
        Target::parse("localhost:5000/collections/acme/demo:1.0.0").unwrap(),
        Target::Reference {
            host: "localhost:5000".into(),
            repo: "collections/acme/demo".into(),
            tag: RefTag::Tag("1.0.0".into())
        }
    );
    let d = format!("sha256:{}", "a".repeat(64));
    let raw = format!("quay.io/me/ee@{d}");
    let t = Target::parse(&raw).unwrap();
    assert_eq!(t.label(), raw);
    match Target::parse("quay.io/me/ee").unwrap() {
        Target::Reference { tag, .. } => assert_eq!(tag.as_str(), "latest"),
        other => panic!("{other:?}"),
    }
    assert!(Target::parse("quay.io/Me/ee").is_err());
    assert!(Target::parse("quay.io/me/ee:").is_err());
}

#[test]
fn tag_selection() {
    let tags: Vec<String> = [
        "latest",
        "1.0.0",
        "1.2.0",
        "2.0.0-rc1",
        "1.10.0",
        "1.2.1_build.5",
        "junk",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let pick = |spec: &str| select_tag(&tags, &VersionSpec::parse(spec).unwrap()).map(|x| x.0);
    // Latest skips prereleases; 1.10 sorts above 1.2.
    assert_eq!(pick("").as_deref(), Some("1.10.0"));
    assert_eq!(pick("latest").as_deref(), Some("1.10.0"));
    assert_eq!(pick("1.0.0").as_deref(), Some("1.0.0"));
    assert_eq!(pick(">=1.0,<1.5").as_deref(), Some("1.2.1_build.5"));
    assert_eq!(pick(">=2.0.0-rc0").as_deref(), Some("2.0.0-rc1"));
    assert_eq!(pick(">=3"), None);
    assert_eq!(
        tag_version("1.2.1_build.5").unwrap().to_string(),
        "1.2.1+build.5"
    );
}

#[test]
fn pep440_versions() {
    let p = |v: &str| to_pep440(&semver::Version::parse(v).unwrap());
    assert_eq!(p("1.2.0").unwrap(), "1.2.0");
    assert_eq!(p("1.0.0-beta.2").unwrap(), "1.0.0b2");
    assert_eq!(p("1.0.0-alpha").unwrap(), "1.0.0a0");
    assert_eq!(p("2.0.0-rc1").unwrap(), "2.0.0rc1");
    assert_eq!(p("1.0.0-dev.3").unwrap(), "1.0.0.dev3");
    assert_eq!(p("1.0.0+Build-7").unwrap(), "1.0.0+build.7");
    assert!(p("1.0.0-snapshot").is_err());
}
