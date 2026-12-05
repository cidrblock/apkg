//! Will ansible-core use what apkg installed?
//!
//! ansible-core looks for a collection in its configured collections path
//! (`ANSIBLE_COLLECTIONS_PATH`, else `[defaults] collections_path` in
//! `ansible.cfg`, else `~/.ansible/collections:/usr/share/ansible/collections`)
//! **before** `sys.path`, where a virtualenv's collections live. So a stray
//! `cisco.ios` in `~/.ansible/collections` silently wins over the one apkg
//! put in the venv. This module works out that search path the way
//! ansible-core does and finds those shadows.
//!
//! `--isolation` (as ade's `--isolation-mode`):
//! * `warn` (default): install, then name every shadowed collection.
//! * `cfg`: point `./ansible.cfg` `collections_path` at the workspace, so
//!   only the venv (or the `-p` directory) is used.
//! * `restrictive`: refuse to install while any collection sits on the
//!   configured path.
//! * `none`: no checks.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::Serialize;

use crate::galaxy::ansible_cfg::{Inputs, boolean};

mod cfg;
mod edit;
pub use cfg::{Action, CfgAction};
pub use edit::set_collections_path;

/// How apkg keeps a workspace isolated from collections outside it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Install, then warn about collections that shadow the installed ones.
    #[default]
    Warn,
    /// Write `collections_path` to `./ansible.cfg` so only this workspace's
    /// collections are used.
    Cfg,
    /// Fail while any collection is on ansible's configured collections path.
    Restrictive,
    /// No isolation checks.
    None,
}

/// Where the collections path came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Env(&'static str),
    Config(PathBuf),
    Default,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Origin::Env(var) => write!(f, "${var}"),
            Origin::Config(p) => write!(f, "{}", p.display()),
            Origin::Default => f.write_str("ansible-core default"),
        }
    }
}

/// ansible-core's configured collections path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPath {
    /// Configured directories, in order, as ansible-core resolves them
    /// (a trailing `ansible_collections` stripped).
    pub dirs: Vec<PathBuf>,
    pub origin: Origin,
    /// `collections_scan_sys_path`: whether `sys.path` (and so any
    /// virtualenv) is searched at all.
    pub scan_sys_path: bool,
}

const ENV_PATH: &str = "ANSIBLE_COLLECTIONS_PATH";
/// Removed in ansible-core 2.19, still read by older releases.
const ENV_PATHS: &str = "ANSIBLE_COLLECTIONS_PATHS";
const ENV_SCAN: &str = "ANSIBLE_COLLECTIONS_SCAN_SYS_PATH";

impl SearchPath {
    /// Resolve the search path from the environment and `ansible.cfg` in
    /// `inputs`. Relative entries resolve against `cwd` (environment) or
    /// the config file's directory (`ansible.cfg`), as in ansible-core.
    pub fn resolve(inputs: &Inputs, cwd: &Path) -> Self {
        let home = inputs.home.as_deref();
        let env = |k: &str| inputs.env.get(k).filter(|v| !v.trim().is_empty());
        let cfg = |key: &str| {
            let (path, ini) = inputs.config.as_ref()?;
            let v = unquote(ini.get("defaults", key)?.trim());
            (!v.is_empty()).then(|| (path.clone(), v.to_owned()))
        };
        let (raw, base, origin) = if let Some(v) = env(ENV_PATH) {
            (v.clone(), cwd.to_path_buf(), Origin::Env(ENV_PATH))
        } else if let Some(v) = env(ENV_PATHS) {
            (v.clone(), cwd.to_path_buf(), Origin::Env(ENV_PATHS))
        } else if let Some((path, v)) = cfg("collections_path").or_else(|| cfg("collections_paths"))
        {
            let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
            (v, base, Origin::Config(path))
        } else {
            let ansible_home = env("ANSIBLE_HOME")
                .cloned()
                .map(|h| resolve_entry(&h, cwd, home))
                .or_else(|| {
                    let (path, h) = cfg("home")?;
                    Some(resolve_entry(&h, path.parent()?, home))
                })
                .or_else(|| home.map(|h| h.join(".ansible")))
                .unwrap_or_else(|| PathBuf::from(".ansible"));
            let raw = format!(
                "{}:/usr/share/ansible/collections",
                ansible_home.join("collections").display()
            );
            (raw, cwd.to_path_buf(), Origin::Default)
        };
        let mut dirs: Vec<PathBuf> = Vec::new();
        for part in raw.split(':').map(str::trim).filter(|p| !p.is_empty()) {
            let mut p = resolve_entry(part, &base, home);
            if p.file_name().is_some_and(|n| n == "ansible_collections") {
                p.pop();
            }
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
        let scan_sys_path = env(ENV_SCAN)
            .cloned()
            .or_else(|| cfg("collections_scan_sys_path").map(|(_, v)| v))
            .and_then(|v| boolean(&v))
            .unwrap_or(true);
        Self {
            dirs,
            origin,
            scan_sys_path,
        }
    }

    /// Every collection installed in the configured directories, in search
    /// order (the first of a name is the one ansible-core uses).
    pub fn collections(&self, skip: Option<&Path>) -> Vec<Found> {
        self.dirs
            .iter()
            .filter(|d| skip.is_none_or(|s| !same_dir(d, s)))
            .flat_map(|d| collections_in(&d.join("ansible_collections")))
            .collect()
    }

    /// Index of `dir` in the configured directories.
    pub fn position(&self, dir: &Path) -> Option<usize> {
        self.dirs.iter().position(|d| same_dir(d, dir))
    }
}

/// ansible-core's `unfrackpath`: `~` and `$VAR` expanded, relative to
/// `base`, `.`/`..` collapsed lexically (symlinks are not followed).
fn resolve_entry(raw: &str, base: &Path, home: Option<&Path>) -> PathBuf {
    let expanded = expand_vars(raw);
    let p = match (expanded.strip_prefix('~'), home) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => {
            h.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(&expanded),
    };
    let p = if p.is_absolute() { p } else { base.join(p) };
    normalize(&p)
}

/// `$NAME` and `${NAME}` from the process environment; unknown names stay.
fn expand_vars(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let (name, len) = if let Some(b) = after.strip_prefix('{') {
            match b.find('}') {
                Some(end) => (&b[..end], end + 2),
                None => ("", 0),
            }
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], end)
        };
        match std::env::var(name).ok().filter(|_| !name.is_empty()) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[i..i + 1 + len]),
        }
        rest = &after[len..];
    }
    out.push_str(rest);
    out
}

fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn unquote(v: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return inner;
        }
    }
    v
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => normalize(a) == normalize(b),
    }
}

/// A collection found in a directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub fqcn: String,
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Collections under an `ansible_collections` directory: `<ns>/<name>`
/// directories holding `MANIFEST.json` or `galaxy.yml`, sorted by name.
pub fn collections_in(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for ns in subdirs(root) {
        for coll in subdirs(&ns) {
            let manifest = coll.join("MANIFEST.json");
            let galaxy = coll.join("galaxy.yml");
            if !manifest.is_file() && !galaxy.is_file() {
                continue;
            }
            let fqcn = format!(
                "{}.{}",
                ns.file_name().unwrap_or_default().to_string_lossy(),
                coll.file_name().unwrap_or_default().to_string_lossy()
            );
            out.push(Found {
                fqcn,
                version: version_of(&manifest, &galaxy),
                path: coll,
            });
        }
    }
    out
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| !n.starts_with('.') && !n.contains('-'))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn version_of(manifest: &Path, galaxy: &Path) -> Option<String> {
    if let Ok(bytes) = std::fs::read(manifest) {
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        return v["collection_info"]["version"].as_str().map(str::to_owned);
    }
    let text = std::fs::read_to_string(galaxy).ok()?;
    let v: yaml_serde::Value = yaml_serde::from_str(&text).ok()?;
    v.get("version")?.as_str().map(str::to_owned)
}

/// Collections in a virtualenv's `site-packages/ansible_collections`.
pub fn venv_collections(venv: &Path) -> Vec<Found> {
    site_packages(venv)
        .iter()
        .flat_map(|site| collections_in(&site.join("ansible_collections")))
        .collect()
}

/// The `site-packages` directories of a virtualenv that exist
/// (`lib/pythonX.Y/site-packages`, `lib64/...`, `Lib/site-packages`), with
/// `lib64` dropped when it is a link to `lib`.
pub fn site_packages(venv: &Path) -> Vec<PathBuf> {
    let mut sites: Vec<PathBuf> = Vec::new();
    for lib in ["lib", "lib64"] {
        let mut pys = subdirs_any(&venv.join(lib));
        pys.sort();
        for py in pys {
            let site = py.join("site-packages");
            if site.is_dir() && !sites.iter().any(|s| same_dir(s, &site)) {
                sites.push(site);
            }
        }
    }
    let win = venv.join("Lib").join("site-packages");
    if win.is_dir() && !sites.iter().any(|s| same_dir(s, &win)) {
        sites.push(win);
    }
    sites
}

fn subdirs_any(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

/// Where this install put collections.
#[derive(Debug, Clone, Copy)]
pub enum Dest<'a> {
    Venv(&'a Path),
    CollectionsPath(&'a Path),
}

/// A collection outside the destination that ansible-core finds first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shadow {
    pub fqcn: String,
    /// The copy ansible-core will use.
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The version apkg installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
}

/// What the check found, for the install report.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct IsolationReport {
    pub mode: String,
    /// ansible-core's collections path, in order.
    pub collections_path: Vec<String>,
    /// Where that path came from.
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansible_cfg: Option<CfgAction>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadows: Vec<Shadow>,
    /// Problems other than shadows (venv not searched, `-p` directory not
    /// on the path).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The collections in `installed` (`fqcn → version`) that a collection
/// earlier on ansible-core's search path hides.
pub fn shadows(
    sp: &SearchPath,
    dest: Dest<'_>,
    installed: &HashMap<String, String>,
) -> Vec<Shadow> {
    let dirs: &[PathBuf] = match dest {
        Dest::Venv(_) => &sp.dirs,
        // Only directories before the destination come first.
        Dest::CollectionsPath(p) => match sp.position(p) {
            Some(i) => &sp.dirs[..i],
            None => &[],
        },
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in dirs {
        for f in collections_in(&d.join("ansible_collections")) {
            if let Some(v) = installed.get(&f.fqcn)
                && seen.insert(f.fqcn.clone())
            {
                out.push(Shadow {
                    installed: Some(v.clone()),
                    fqcn: f.fqcn,
                    path: f.path,
                    version: f.version,
                });
            }
        }
    }
    out.sort_by(|a, b| a.fqcn.cmp(&b.fqcn));
    out
}

/// Before installing: in `cfg` mode point `./ansible.cfg` at the
/// destination; in `restrictive` mode fail while any collection is on the
/// configured path. Returns what was done to `ansible.cfg`.
pub fn preflight(
    mode: Mode,
    inputs: &Inputs,
    cwd: &Path,
    dest: Dest<'_>,
    dry_run: bool,
) -> Result<Option<CfgAction>> {
    match mode {
        Mode::Warn | Mode::None => Ok(None),
        Mode::Restrictive => {
            let sp = SearchPath::resolve(inputs, cwd);
            if matches!(dest, Dest::Venv(_)) && !sp.scan_sys_path {
                bail!(
                    "collections_scan_sys_path is off ({}), so ansible-core never looks in a \
                     virtualenv",
                    scan_origin(inputs)
                );
            }
            let skip = match dest {
                Dest::CollectionsPath(p) => Some(p),
                Dest::Venv(_) => None,
            };
            let found = sp.collections(skip);
            if !found.is_empty() {
                bail!(
                    "--isolation restrictive: {} on ansible-core's collections path ({}) \
                     would be used instead of, or alongside, what apkg installs:\n{}\n\
                     remove them, or use --isolation cfg to point ./ansible.cfg at this workspace",
                    plural(found.len(), "collection"),
                    sp.origin,
                    list(&found)
                );
            }
            Ok(None)
        }
        Mode::Cfg => cfg::apply(inputs, cwd, dest, dry_run).map(Some),
    }
}

/// After installing: which installed collections are shadowed, and whether
/// ansible-core will see the destination at all.
pub fn check(
    mode: Mode,
    inputs: &Inputs,
    cwd: &Path,
    dest: Dest<'_>,
    installed: &HashMap<String, String>,
) -> IsolationReport {
    let sp = SearchPath::resolve(inputs, cwd);
    let mut report = IsolationReport {
        mode: format!("{mode:?}").to_lowercase(),
        collections_path: sp.dirs.iter().map(|d| d.display().to_string()).collect(),
        origin: sp.origin.to_string(),
        ..IsolationReport::default()
    };
    match dest {
        Dest::Venv(venv) if !sp.scan_sys_path => report.warnings.push(format!(
            "collections_scan_sys_path is off ({}): ansible-core will not use the collections in {}",
            scan_origin(inputs),
            venv.display()
        )),
        Dest::CollectionsPath(p) if sp.position(p).is_none() => report.warnings.push(format!(
            "{} is not on ansible-core's collections path ({}); ansible-core will not find these \
             collections unless it is (use --isolation cfg, or set {ENV_PATH})",
            p.display(),
            sp.origin
        )),
        _ => {}
    }
    report.shadows = shadows(&sp, dest, installed);
    report
}

fn scan_origin(inputs: &Inputs) -> String {
    if inputs.env.contains_key(ENV_SCAN) {
        format!("${ENV_SCAN}")
    } else {
        inputs
            .config
            .as_ref()
            .map(|(p, _)| p.display().to_string())
            .unwrap_or_default()
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Up to ten collections, one per line.
fn list(found: &[Found]) -> String {
    let mut lines: Vec<String> = found
        .iter()
        .take(10)
        .map(|f| match &f.version {
            Some(v) => format!("  {} {v}  {}", f.fqcn, f.path.display()),
            None => format!("  {}  {}", f.fqcn, f.path.display()),
        })
        .collect();
    if found.len() > 10 {
        lines.push(format!("  … and {} more", found.len() - 10));
    }
    lines.join("\n")
}

impl IsolationReport {
    /// Human lines for the install report.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(a) = &self.ansible_cfg {
            out.push(a.to_string());
        }
        out.extend(self.warnings.iter().cloned());
        if !self.shadows.is_empty() {
            let what = if self.shadows.len() == 1 {
                "1 installed collection is".to_owned()
            } else {
                format!("{} installed collections are", self.shadows.len())
            };
            let mut s = format!(
                "{what} hidden by an earlier copy on ansible-core's collections path ({}):",
                self.origin
            );
            for sh in &self.shadows {
                let theirs = sh.version.as_deref().unwrap_or("unknown version");
                let ours = sh.installed.as_deref().unwrap_or("?");
                s.push_str(&format!(
                    "\n    {} {theirs} at {} is used, not {ours}",
                    sh.fqcn,
                    sh.path.display()
                ));
            }
            s.push_str(
                "\n  remove those copies, or rerun with --isolation cfg to point ./ansible.cfg at \
                 this workspace",
            );
            out.push(s);
        }
        out
    }
}

#[cfg(test)]
mod tests;
