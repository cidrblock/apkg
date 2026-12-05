use super::pep440::{collection_satisfies, satisfies};

#[test]
fn pep440_specs() {
    for (spec, v, want) in [
        (">=2.15.0", "2.19.4", true),
        (">=2.15.0", "2.14.9", false),
        (">=2.16,<2.19", "2.18.1", true),
        (">=2.16,<2.19", "2.19.0", false),
        ("<2.19", "2.19.0rc1", false),
        ("<2.19", "2.18.0rc1", true),
        (">=2.15", "2.21.0.dev0", true),
        (">=2.20", "2.20.0rc1", false),
        ("~=2.17", "2.19.0", true),
        ("~=2.17.1", "2.18.0", false),
        ("==2.19.*", "2.19.7", true),
        ("!=2.19.*", "2.19.7", false),
        ("==2.19", "2.19.0", true),
        (">2.19.0", "2.19.0", false),
        (">=2.15.0", "2.19.4+local", true),
    ] {
        assert_eq!(satisfies(spec, v), Some(want), "{spec} vs {v}");
    }
    assert_eq!(satisfies(">=x", "2.19.0"), None);
    assert_eq!(satisfies("~=2", "2.19.0"), None);
}

#[test]
fn collection_ranges() {
    for (spec, v, want) in [
        ("*", "1.0.0", true),
        ("", "1.0.0-beta.1", true),
        (">=2.0.0", "1.5.0", false),
        (">=1.0.0,<2.0.0", "1.9.9", true),
        (">=1.0.0, <2.0.0", "2.0.0", false),
        ("1.2.3", "1.2.3", true),
        ("1.2.3", "1.2.4", false),
        ("!=1.2.3", "1.2.4", true),
        (">=2.0.0", "2.0.0-rc1", false),
        (">=2.0.0-rc1", "2.0.0", true),
    ] {
        assert_eq!(collection_satisfies(spec, v), Some(want), "{spec} vs {v}");
    }
    assert_eq!(collection_satisfies(">=1.0.0", "not-semver"), None);
}
