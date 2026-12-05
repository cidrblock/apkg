use std::collections::BTreeMap;
use std::sync::Mutex;

use super::{Entry, tarball};
use crate::install::archive::Archive;
use crate::install::resolve::{Fetch, Fetched, Resolution, Root, resolve, split_fqcn};
use crate::install::version::{VersionSpec, select_tag};

type Deps = Vec<(&'static str, &'static str)>;

/// In-memory registry: `fqcn → version → dependencies`.
#[derive(Default)]
struct Fake {
    published: BTreeMap<String, BTreeMap<String, Deps>>,
    fetched: Mutex<Vec<String>>,
}

impl Fake {
    fn with(mut self, fqcn: &str, version: &str, deps: &[(&'static str, &'static str)]) -> Self {
        self.published
            .entry(fqcn.into())
            .or_default()
            .insert(version.into(), deps.to_vec());
        self
    }

    fn pulls(&self, fqcn: &str) -> usize {
        self.fetched
            .lock()
            .unwrap()
            .iter()
            .filter(|f| *f == fqcn)
            .count()
    }
}

pub(super) fn fetched(fqcn: &str, version: &str, deps: &[(&str, &str)]) -> Fetched {
    let (ns, name) = split_fqcn(fqcn).unwrap();
    let deps: serde_json::Map<_, _> = deps
        .iter()
        .map(|(d, r)| ((*d).to_owned(), serde_json::Value::from(*r)))
        .collect();
    let m = serde_json::json!({
        "collection_info": {
            "namespace": ns, "name": name, "version": version,
            "authors": ["A"], "readme": "README.md", "description": "d",
            "license": ["MIT"], "tags": [], "dependencies": deps,
            "repository": "https://example.invalid/r",
        },
        "format": 1
    })
    .to_string();
    let bytes = tarball(&[
        Entry::File("MANIFEST.json", &m, 0o644),
        Entry::File("README.md", "# x\n", 0o644),
    ]);
    Fetched {
        reference: format!("reg/collections/{ns}/{name}:{version}"),
        digest: format!("sha256:{fqcn}-{version}"),
        layer_digest: format!("sha256:layer-{fqcn}-{version}"),
        archive: Archive::from_bytes(&bytes).unwrap(),
        mutable: false,
        extras: Vec::new(),
    }
}

impl Fetch for Fake {
    async fn fetch(&self, ns: &str, name: &str, spec: &VersionSpec) -> anyhow::Result<Fetched> {
        let fqcn = format!("{ns}.{name}");
        self.fetched.lock().unwrap().push(fqcn.clone());
        let versions = self
            .published
            .get(&fqcn)
            .ok_or_else(|| anyhow::anyhow!("{fqcn} not published"))?;
        let tags: Vec<String> = versions.keys().cloned().collect();
        let (tag, _) =
            select_tag(&tags, spec).ok_or_else(|| anyhow::anyhow!("no version matches {spec}"))?;
        Ok(fetched(&fqcn, &tag, &versions[&tag]))
    }
}

fn named(fqcn: &str, spec: &str) -> Root {
    let (ns, name) = split_fqcn(fqcn).unwrap();
    Root::Named {
        namespace: ns.into(),
        name: name.into(),
        spec: VersionSpec::parse(spec).unwrap(),
    }
}

fn run(reg: &Fake, roots: Vec<Root>, follow: bool) -> anyhow::Result<Resolution> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(resolve(reg, roots, follow))
}

fn chosen(res: &Resolution) -> Vec<String> {
    res.nodes
        .iter()
        .map(|n| format!("{} {}", n.fqcn(), n.version))
        .collect()
}

fn network() -> Fake {
    Fake::default()
        .with(
            "cisco.ios",
            "11.0.0",
            &[
                ("ansible.netcommon", ">=7.0.0"),
                ("ansible.utils", ">=5.0.0"),
            ],
        )
        .with(
            "ansible.netcommon",
            "7.1.0",
            &[("ansible.utils", ">=5.0.0,<7.0.0")],
        )
        .with("ansible.netcommon", "8.0.0-beta.1", &[])
        .with("ansible.utils", "5.1.0", &[])
        .with("ansible.utils", "6.0.0", &[])
        .with("ansible.utils", "7.0.0", &[])
}

#[test]
fn fqcn_names() {
    assert_eq!(split_fqcn("cisco.ios"), Some(("cisco", "ios")));
    assert_eq!(split_fqcn("my_ns.coll2"), Some(("my_ns", "coll2")));
    for bad in ["cisco", ".ios", "cisco.", "a.b.c", "a-b.c", "a/b.c"] {
        assert_eq!(split_fqcn(bad), None, "{bad}");
    }
}

#[test]
fn whole_graph_resolves_each_once() {
    let reg = Fake::default()
        .with("a.one", "1.0.0", &[("z.base", ">=1.0.0"), ("m.mid", "*")])
        .with("a.two", "1.0.0", &[("z.base", "*")])
        .with("m.mid", "2.0.0", &[("z.base", "<2.0.0")])
        .with("z.base", "1.0.0", &[])
        .with("z.base", "1.4.0", &[])
        .with("z.base", "2.0.0-rc.1", &[]);
    let res = run(&reg, vec![named("a.one", ""), named("a.two", "")], true).unwrap();
    assert_eq!(
        chosen(&res),
        ["a.one 1.0.0", "a.two 1.0.0", "m.mid 2.0.0", "z.base 1.4.0"]
    );
    assert_eq!(reg.pulls("z.base"), 1);
    let base = &res.nodes[3];
    assert!(!base.requested());
    assert_eq!(
        base.required_by(),
        ["a.one 1.0.0", "a.two 1.0.0", "m.mid 2.0.0"]
    );
    assert!(res.nodes[0].requested());
    assert!(res.not_followed.is_empty());
}

#[test]
fn conflict_names_both_sides_and_command_line_fixes_it() {
    let err = run(&network(), vec![named("cisco.ios", "")], true)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("conflicting versions of ansible.utils"),
        "{err}"
    );
    assert!(
        err.contains("ansible.netcommon 7.1.0 needs >=5.0.0, <7.0.0"),
        "{err}"
    );
    assert!(
        err.contains("7.0.0 was chosen because cisco.ios 11.0.0 needs >=5.0.0"),
        "{err}"
    );
    assert!(err.contains("ansible.utils:<version>"), "{err}");

    let res = run(
        &network(),
        vec![named("cisco.ios", ""), named("ansible.utils", "6.0.0")],
        true,
    )
    .unwrap();
    assert_eq!(
        chosen(&res),
        [
            "cisco.ios 11.0.0",
            "ansible.utils 6.0.0",
            "ansible.netcommon 7.1.0"
        ]
    );
    let utils = &res.nodes[1];
    assert!(utils.requested());
    assert_eq!(
        utils.required_by(),
        ["cisco.ios 11.0.0", "ansible.netcommon 7.1.0"]
    );
}

#[test]
fn no_deps_lists_what_was_skipped() {
    let reg = network();
    let res = run(&reg, vec![named("cisco.ios", "")], false).unwrap();
    assert_eq!(chosen(&res), ["cisco.ios 11.0.0"]);
    assert_eq!(reg.pulls("ansible.utils"), 0);
    let skipped: Vec<_> = res.not_followed.keys().cloned().collect();
    assert_eq!(skipped, ["ansible.netcommon", "ansible.utils"]);

    let res = run(
        &network(),
        vec![named("cisco.ios", ""), named("ansible.utils", "5.1.0")],
        false,
    )
    .unwrap();
    let skipped: Vec<_> = res.not_followed.keys().cloned().collect();
    assert_eq!(skipped, ["ansible.netcommon"]);
}

#[test]
fn missing_or_bad_dependencies() {
    let reg = Fake::default().with("a.one", "1.0.0", &[("z.gone", ">=1.0.0")]);
    let err = format!(
        "{:#}",
        run(&reg, vec![named("a.one", "")], true).unwrap_err()
    );
    assert!(
        err.contains("resolving z.gone >=1.0.0, needed by a.one 1.0.0"),
        "{err}"
    );
    assert!(err.contains("not published"), "{err}");

    let reg = Fake::default().with("a.one", "1.0.0", &[("notafqcn", "*")]);
    let err = run(&reg, vec![named("a.one", "")], true)
        .unwrap_err()
        .to_string();
    assert!(err.contains("not a namespace.name"), "{err}");

    let reg = Fake::default().with("a.one", "1.0.0", &[("z.base", "bogus range")]);
    let err = format!(
        "{:#}",
        run(&reg, vec![named("a.one", "")], true).unwrap_err()
    );
    assert!(err.contains("dependency z.base 'bogus range'"), "{err}");
}

#[test]
fn pinned_roots() {
    let reg = Fake::default()
        .with("z.base", "1.0.0", &[])
        .with("z.base", "2.0.0", &[]);
    let pin = || Root::Pinned(Box::new(fetched("a.one", "3.0.0", &[("z.base", "<2.0.0")])));
    let res = run(&reg, vec![pin()], true).unwrap();
    assert_eq!(chosen(&res), ["a.one 3.0.0", "z.base 1.0.0"]);
    assert_eq!(
        reg.pulls("a.one"),
        0,
        "a full reference is not looked up again"
    );

    let res = run(&reg, vec![pin(), pin()], true).unwrap();
    assert_eq!(res.nodes.len(), 2);

    let mut other = fetched("a.one", "3.0.0", &[]);
    other.digest = "sha256:different".into();
    let err = run(&reg, vec![pin(), Root::Pinned(Box::new(other))], true)
        .unwrap_err()
        .to_string();
    assert!(err.contains("named twice with different content"), "{err}");

    // A named root resolved first wins over a pinned root's dependency.
    let res = run(&reg, vec![pin(), named("z.base", "1.0.0")], true).unwrap();
    assert_eq!(chosen(&res), ["a.one 3.0.0", "z.base 1.0.0"]);
    assert!(res.nodes[1].requested());
}
