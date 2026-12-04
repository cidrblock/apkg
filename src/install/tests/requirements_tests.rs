use crate::install::requirements::parse;
use crate::install::target::{RefTag, Target};
use crate::install::version::VersionSpec;

fn spec(t: &Target) -> String {
    match t {
        Target::Collection { spec, .. } => spec.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn collections_in_galaxy_format() {
    let r = parse(
        r#"
collections:
  - cisco.ios
  - name: ansible.utils
    version: ">=6.0.0,<7.0.0"
  - name: ansible.netcommon
    version: "==7.1.0"
    type: galaxy
  - name: community.general
    version: "*"
    source: https://galaxy.ansible.com
  - name: acme.num
    version: 2.0.0
  - name: quay.io/me/collections/acme/demo:1.0.0
    type: oci
roles:
  - name: geerlingguy.java
"#,
    )
    .unwrap();
    let labels: Vec<String> = r.targets.iter().map(Target::label).collect();
    assert_eq!(labels[0], "cisco.ios");
    assert_eq!(spec(&r.targets[1]), ">=6.0.0, <7.0.0");
    assert_eq!(
        r.targets[2],
        Target::Collection {
            namespace: "ansible".into(),
            name: "netcommon".into(),
            spec: VersionSpec::Exact(semver::Version::new(7, 1, 0)),
        }
    );
    assert_eq!(spec(&r.targets[3]), "latest", "'*' is the newest release");
    assert_eq!(spec(&r.targets[4]), "2.0.0");
    assert_eq!(
        r.targets[5],
        Target::Reference {
            host: "quay.io".into(),
            repo: "me/collections/acme/demo".into(),
            tag: RefTag::Tag("1.0.0".into()),
        }
    );
    assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
    assert!(r.warnings[0].contains("roles"), "{:?}", r.warnings);
    assert!(r.warnings[1].contains("community.general: 'source'"));
}

#[test]
fn empty_files() {
    for text in [
        "",
        "---\n",
        "collections:\n",
        "collections: []\nroles: []\n",
    ] {
        let r = parse(text).unwrap();
        assert!(r.targets.is_empty() && r.warnings.is_empty(), "{text:?}");
    }
}

#[test]
fn rejected() {
    let err = |text: &str| format!("{:#}", parse(text).unwrap_err());
    assert!(err("- geerlingguy.java\n").contains("roles-only"));
    assert!(err("collections: cisco.ios\n").contains("must be a list"));
    assert!(err("execution_environments: [x]\n").contains("'execution_environments'"));
    assert!(err("collections:\n  - version: 1.0.0\n").contains("missing 'name'"));
    assert!(err("collections:\n  - name: a.b\n    type: git\n").contains("type 'git'"));
    assert!(err("collections:\n  - name: a.b\n    branch: x\n").contains("'branch'"));
    assert!(err("collections:\n  - ee:my-ee:1\n").contains("EEs cannot"));
    assert!(
        err("collections:\n  - name: quay.io/me/x:1\n    version: 1.0.0\n")
            .contains("drop 'version'")
    );
    let e = err("collections:\n  - a.b\n  - Not.Valid\n");
    assert!(e.contains("collections entry 2"), "{e}");
}
