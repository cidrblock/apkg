//! Collection dependency resolution.
//!
//! apkg resolves collection-to-collection dependencies itself, against
//! registry tags, so collection names never reach pip/uv (see
//! docs/src/content/docs/design/install.md, "Dependency confusion").
//!
//! Breadth-first from the requested collections: each collection gets the
//! highest version satisfying every range seen so far. Requested
//! collections are resolved before any dependency, so a version named on
//! the command line wins. A later range the chosen version does not
//! satisfy is an error naming both sides. No backtracking: collection
//! graphs are shallow and ansible-galaxy does not backtrack either.

use std::collections::{BTreeMap, HashMap, VecDeque};

use anyhow::{Context, Result, bail};
use semver::Version;

use super::archive::Archive;
use super::version::VersionSpec;

/// A collection artifact pulled from the registry and verified.
#[derive(Debug, Clone)]
pub struct Fetched {
    /// Where it came from (`host/repo:tag` or `host/repo@digest`).
    pub reference: String,
    /// Manifest digest.
    pub digest: String,
    /// Digest of the tarball layer.
    pub layer_digest: String,
    pub archive: Archive,
    /// Contents can change without a version bump (local checkout,
    /// tarball file or URL): always reinstalled into a virtualenv.
    pub mutable: bool,
    /// Optional dependency groups to install with it (`.[test]`).
    pub extras: Vec<String>,
}

impl Fetched {
    fn version(&self) -> Result<Version> {
        let raw = &self.archive.info.version;
        Version::parse(raw).with_context(|| {
            format!(
                "{} has version '{raw}', which is not SemVer",
                self.archive.fqcn()
            )
        })
    }
}

/// Finds and pulls collections by name.
// Generic only (never `dyn`), so a native async fn is fine here.
#[allow(async_fn_in_trait)]
pub trait Fetch {
    /// The highest published version of `namespace.name` matching `spec`.
    async fn fetch(&self, namespace: &str, name: &str, spec: &VersionSpec) -> Result<Fetched>;
}

/// A collection named on the command line.
#[derive(Debug)]
pub enum Root {
    /// `ns.name[:spec]`: resolved against the registry.
    Named {
        namespace: String,
        name: String,
        spec: VersionSpec,
    },
    /// A full reference, already pulled.
    Pinned(Box<Fetched>),
}

/// Who asked for a collection, and for which versions.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// `ns.name version` of the requiring collection; `None` for the
    /// command line.
    pub by: Option<String>,
    pub spec: VersionSpec,
}

impl Want {
    fn describe(&self) -> String {
        match &self.by {
            Some(by) => format!("{by} needs {}", self.spec),
            None => format!("the command line asks for {}", self.spec),
        }
    }
}

/// One collection to install.
#[derive(Debug, Clone)]
pub struct Node {
    pub fetched: Fetched,
    pub version: Version,
    pub wants: Vec<Want>,
}

impl Node {
    pub fn fqcn(&self) -> String {
        self.fetched.archive.fqcn()
    }

    /// Requested on the command line (not only as a dependency).
    pub fn requested(&self) -> bool {
        self.wants.iter().any(|w| w.by.is_none())
    }

    /// The collections that depend on this one.
    pub fn required_by(&self) -> Vec<String> {
        self.wants.iter().filter_map(|w| w.by.clone()).collect()
    }
}

/// The outcome of resolution.
#[derive(Debug, Default)]
pub struct Resolution {
    /// Requested collections first, then dependencies breadth-first.
    pub nodes: Vec<Node>,
    /// Dependencies not followed (`--no-deps`), `fqcn → range`.
    pub not_followed: BTreeMap<String, String>,
}

/// Split `ns.name`.
pub fn split_fqcn(fqcn: &str) -> Option<(&str, &str)> {
    let (ns, name) = fqcn.split_once('.')?;
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (ok(ns) && ok(name)).then_some((ns, name))
}

struct Pending {
    namespace: String,
    name: String,
    want: Want,
}

/// Resolve `roots` and, with `follow`, their collection dependencies.
pub async fn resolve<F: Fetch>(src: &F, roots: Vec<Root>, follow: bool) -> Result<Resolution> {
    let mut res = Resolution::default();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut queue: VecDeque<Pending> = VecDeque::new();
    let mut pinned_deps: Vec<usize> = Vec::new();

    for root in roots {
        match root {
            Root::Named {
                namespace,
                name,
                spec,
            } => queue.push_back(Pending {
                namespace,
                name,
                want: Want { by: None, spec },
            }),
            Root::Pinned(fetched) => {
                let fqcn = fetched.archive.fqcn();
                let version = fetched.version()?;
                if let Some(&i) = index.get(&fqcn) {
                    let have = &res.nodes[i].fetched;
                    if have.digest != fetched.digest {
                        bail!(
                            "{fqcn} is named twice with different content: {} and {}",
                            have.reference,
                            fetched.reference
                        );
                    }
                    continue;
                }
                let want = Want {
                    by: None,
                    spec: VersionSpec::Exact(version.clone()),
                };
                index.insert(fqcn, res.nodes.len());
                pinned_deps.push(res.nodes.len());
                res.nodes.push(Node {
                    fetched: *fetched,
                    version,
                    wants: vec![want],
                });
            }
        }
    }
    // Dependencies of full references queue behind every named root.
    for i in pinned_deps {
        enqueue_deps(&res.nodes[i], &mut queue)?;
    }

    while let Some(p) = queue.pop_front() {
        let fqcn = format!("{}.{}", p.namespace, p.name);
        if let Some(&i) = index.get(&fqcn) {
            let node = &mut res.nodes[i];
            if !matches(&p.want.spec, &node.version) {
                let chosen: Vec<String> = node.wants.iter().map(Want::describe).collect();
                bail!(
                    "conflicting versions of {fqcn}: {}, but {} was chosen because {}. \
                     Name a version that suits both on the command line ({fqcn}:<version>)",
                    p.want.describe(),
                    node.version,
                    chosen.join(" and ")
                );
            }
            if !node.wants.contains(&p.want) {
                node.wants.push(p.want);
            }
            continue;
        }
        if !follow && p.want.by.is_some() {
            res.not_followed
                .entry(fqcn)
                .or_insert_with(|| p.want.spec.to_string());
            continue;
        }
        let fetched = src
            .fetch(&p.namespace, &p.name, &p.want.spec)
            .await
            .with_context(|| match &p.want.by {
                Some(by) => format!("resolving {fqcn} {}, needed by {by}", p.want.spec),
                None => format!("resolving {fqcn}"),
            })?;
        if fetched.archive.fqcn() != fqcn {
            bail!(
                "{} contains {}, not {fqcn}",
                fetched.reference,
                fetched.archive.fqcn()
            );
        }
        let version = fetched.version()?;
        let node = Node {
            fetched,
            version,
            wants: vec![p.want],
        };
        if follow {
            enqueue_deps(&node, &mut queue)?;
        }
        index.insert(fqcn, res.nodes.len());
        res.nodes.push(node);
    }
    if !follow {
        // Anything that ended up installed anyway is not "missing".
        res.not_followed.retain(|fqcn, _| !index.contains_key(fqcn));
        for node in &res.nodes {
            for (dep, spec) in &node.fetched.archive.info.dependencies {
                if !index.contains_key(dep) {
                    res.not_followed
                        .entry(dep.clone())
                        .or_insert_with(|| spec.clone());
                }
            }
        }
    }
    Ok(res)
}

fn enqueue_deps(node: &Node, queue: &mut VecDeque<Pending>) -> Result<()> {
    let by = format!("{} {}", node.fqcn(), node.version);
    for (dep, raw) in &node.fetched.archive.info.dependencies {
        let (ns, name) = split_fqcn(dep).with_context(|| {
            format!("{by} depends on '{dep}', which is not a namespace.name collection name")
        })?;
        let spec =
            VersionSpec::parse(raw).with_context(|| format!("{by}: dependency {dep} '{raw}'"))?;
        queue.push_back(Pending {
            namespace: ns.to_owned(),
            name: name.to_owned(),
            want: Want {
                by: Some(by.clone()),
                spec,
            },
        });
    }
    Ok(())
}

/// Whether an already chosen version satisfies another request. Unlike
/// tag selection, `latest` accepts whatever was chosen: it only means "no
/// constraint".
fn matches(spec: &VersionSpec, v: &Version) -> bool {
    match spec {
        VersionSpec::Latest => true,
        VersionSpec::Exact(want) => v == want,
        VersionSpec::Range(req) => req.matches(v),
    }
}
