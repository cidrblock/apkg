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

mod lists {
    use crate::config::{Config, Registry};
    use crate::galaxy::ansible_cfg::Inputs;
    use crate::install::cache::Cache;
    use crate::install::source::{Settings, Sources};

    fn names(s: &Sources<'_>) -> Vec<String> {
        s.list.iter().map(|x| x.name.clone()).collect()
    }

    fn build<'a>(
        config: &'a Config,
        cache: &'a Cache,
        reg: Option<&'a Registry>,
        server: Option<&'a str>,
        ansible: &'a Inputs,
    ) -> anyhow::Result<Sources<'a>> {
        Sources::new(&Settings {
            config,
            cache,
            registry: reg,
            server,
            ansible,
        })
    }

    #[test]
    fn default_is_registry_then_ansible_cfg() {
        let config = Config::default();
        let cache = Cache {
            root: "/nonexistent".into(),
        };
        let ansible = Inputs::default();
        let reg = Registry::parse("quay.io/me", false).unwrap();
        let s = build(&config, &cache, Some(&reg), None, &ansible).unwrap();
        assert_eq!(names(&s), ["quay.io", "galaxy"]);
        let s = build(&config, &cache, Some(&reg), Some("galaxy"), &ansible).unwrap();
        assert_eq!(names(&s), ["galaxy"]);
        let err = build(&config, &cache, None, Some("nope"), &ansible)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("no source named 'nope'") && err.contains("galaxy"),
            "{err}"
        );
        let s = build(
            &config,
            &cache,
            None,
            Some("https://hub.example/"),
            &ansible,
        )
        .unwrap();
        assert_eq!(names(&s), ["https://hub.example/"]);
    }

    #[test]
    fn configured_sources_and_namespace_pins() {
        let config: Config = toml::from_str(
            r#"
[[source]]
type = "registry"
url = "registry.internal/platform"
namespaces = ["acme"]

[[source]]
type = "galaxy"
name = "hub"
url = "https://hub.internal/api/galaxy/"

[[source]]
type = "ansible-cfg"
"#,
        )
        .unwrap();
        let cache = Cache {
            root: "/nonexistent".into(),
        };
        let ansible = Inputs::default();
        let s = build(&config, &cache, None, None, &ansible).unwrap();
        assert_eq!(names(&s), ["registry.internal", "hub", "galaxy"]);
        let pick =
            |ns: &str| -> Vec<String> { s.candidates(ns).iter().map(|x| x.name.clone()).collect() };
        assert_eq!(
            pick("acme"),
            ["registry.internal"],
            "pinned: only its source"
        );
        assert_eq!(
            pick("cisco"),
            ["hub", "galaxy"],
            "unpinned: every unpinned source"
        );

        let bad: Config =
            toml::from_str("[[source]]\ntype = \"ansible-cfg\"\nurl = \"x\"\n").unwrap();
        assert!(build(&bad, &cache, None, None, &ansible).is_err());
        let bad: Config = toml::from_str("[[source]]\ntype = \"galaxy\"\n").unwrap();
        let err = build(&bad, &cache, None, None, &ansible)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("needs a url"), "{err}");
    }
}
