use crate::install::source::fallback_prefix;

#[test]
fn fallback_prefixes() {
    let own = "collections/acme/demo";
    assert_eq!(fallback_prefix(own, own), Some(None));
    assert_eq!(
        fallback_prefix("team/x/collections/acme/demo", own),
        Some(Some("team/x".into()))
    );
    assert_eq!(fallback_prefix("other/repo", own), None);
    assert_eq!(fallback_prefix("teamcollections/acme/demo", own), None);
}
