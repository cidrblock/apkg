use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::galaxy::ini::Ini;

mod cfg_tests;

pub(super) fn inputs(env: &[(&str, &str)], cfg: Option<(&Path, &str)>, home: &Path) -> Inputs {
    Inputs {
        env: env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        config: cfg.map(|(p, text)| (p.to_path_buf(), Ini::parse(text).unwrap())),
        home: Some(home.to_path_buf()),
    }
}

/// `<root>/ansible_collections/<ns>/<name>/MANIFEST.json` at `version`.
pub(super) fn put(root: &Path, fqcn: &str, version: &str) {
    let (ns, name) = fqcn.split_once('.').unwrap();
    let dir = root.join("ansible_collections").join(ns).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let json = serde_json::json!({"collection_info": {"version": version}});
    std::fs::write(dir.join("MANIFEST.json"), json.to_string()).unwrap();
}

fn installed(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn default_path_follows_ansible_home() {
    let home = Path::new("/home/u");
    let cwd = Path::new("/work");
    let sp = SearchPath::resolve(&inputs(&[], None, home), cwd);
    assert_eq!(
        sp.dirs,
        [
            PathBuf::from("/home/u/.ansible/collections"),
            PathBuf::from("/usr/share/ansible/collections")
        ]
    );
    assert_eq!(sp.origin, Origin::Default);
    assert!(sp.scan_sys_path);

    let sp = SearchPath::resolve(&inputs(&[("ANSIBLE_HOME", "~/ah")], None, home), cwd);
    assert_eq!(sp.dirs[0], PathBuf::from("/home/u/ah/collections"));

    let cfg = Path::new("/etc/ansible/ansible.cfg");
    let i = inputs(&[], Some((cfg, "[defaults]\nhome = ah\n")), home);
    let sp = SearchPath::resolve(&i, cwd);
    assert_eq!(sp.dirs[0], PathBuf::from("/etc/ansible/ah/collections"));
}

#[test]
fn environment_beats_config_and_resolves_against_cwd() {
    let home = Path::new("/home/u");
    let cfg = Path::new("/proj/ansible.cfg");
    let i = inputs(
        &[(ENV_PATH, "./cols:~/x/ansible_collections:/abs::./cols")],
        Some((cfg, "[defaults]\ncollections_path = /ignored\n")),
        home,
    );
    let sp = SearchPath::resolve(&i, Path::new("/work"));
    assert_eq!(
        sp.dirs,
        [
            PathBuf::from("/work/cols"),
            PathBuf::from("/home/u/x"),
            PathBuf::from("/abs")
        ]
    );
    assert_eq!(sp.origin.to_string(), "$ANSIBLE_COLLECTIONS_PATH");

    let legacy = inputs(&[(ENV_PATHS, "/old")], None, home);
    let sp = SearchPath::resolve(&legacy, Path::new("/work"));
    assert_eq!(sp.dirs, [PathBuf::from("/old")]);
}

#[test]
fn config_paths_resolve_against_the_config_file() {
    let home = Path::new("/home/u");
    let cfg = Path::new("/proj/ansible.cfg");
    let text = "[defaults]\ncollections_path = \"./collections:../shared\"\n\
                collections_scan_sys_path = False\n";
    let sp = SearchPath::resolve(&inputs(&[], Some((cfg, text)), home), Path::new("/x"));
    assert_eq!(
        sp.dirs,
        [PathBuf::from("/proj/collections"), PathBuf::from("/shared")]
    );
    assert_eq!(sp.origin, Origin::Config(cfg.to_path_buf()));
    assert!(!sp.scan_sys_path);

    // The pre-2.10 plural key counts when the singular is absent.
    let i = inputs(
        &[],
        Some((cfg, "[defaults]\ncollections_paths = .\n")),
        home,
    );
    assert_eq!(
        SearchPath::resolve(&i, Path::new("/x")).dirs,
        [PathBuf::from("/proj")]
    );

    // The environment switch wins over the file.
    let i = inputs(
        &[(ENV_SCAN, "yes")],
        Some((cfg, "[defaults]\ncollections_scan_sys_path = no\n")),
        home,
    );
    assert!(SearchPath::resolve(&i, Path::new("/x")).scan_sys_path);
}

#[test]
fn shadows_are_earlier_copies_of_installed_collections() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let user = home.join(".ansible/collections");
    put(&user, "cisco.ios", "9.0.0");
    put(&user, "community.general", "8.0.0");
    let other = t.path().join("other");
    put(&other, "cisco.ios", "1.0.0");
    let var = format!("{}:{}", user.display(), other.display());
    let i = inputs(&[(ENV_PATH, &var)], None, &home);
    let venv = t.path().join("venv");
    let ours = installed(&[("cisco.ios", "11.1.0"), ("ansible.utils", "6.0.0")]);
    let report = check(Mode::Warn, &i, t.path(), Dest::Venv(&venv), &ours);
    assert_eq!(report.shadows.len(), 1, "{report:?}");
    let s = &report.shadows[0];
    assert_eq!(s.fqcn, "cisco.ios");
    assert_eq!(s.version.as_deref(), Some("9.0.0"));
    assert_eq!(s.installed.as_deref(), Some("11.1.0"));
    assert_eq!(s.path, user.join("ansible_collections/cisco/ios"));
    assert!(report.warnings.is_empty());
    let text = report.lines().join("\n");
    assert!(text.contains("1 installed collection is hidden"), "{text}");
    assert!(text.contains("is used, not 11.1.0"), "{text}");
    assert!(text.contains("--isolation cfg"), "{text}");
}

#[test]
fn a_collections_path_is_shadowed_only_by_earlier_entries() {
    let t = tempfile::tempdir().unwrap();
    let (a, b, c) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
    put(&a, "x.early", "1.0.0");
    put(&c, "x.late", "1.0.0");
    let var = format!("{}:{}:{}", a.display(), b.display(), c.display());
    let i = inputs(&[(ENV_PATH, &var)], None, t.path());
    let ours = installed(&[("x.early", "2.0.0"), ("x.late", "2.0.0")]);
    let r = check(Mode::Warn, &i, t.path(), Dest::CollectionsPath(&b), &ours);
    let names: Vec<&str> = r.shadows.iter().map(|s| s.fqcn.as_str()).collect();
    assert_eq!(names, ["x.early"]);
    assert!(r.warnings.is_empty());

    let d = t.path().join("d");
    let r = check(Mode::Warn, &i, t.path(), Dest::CollectionsPath(&d), &ours);
    assert!(r.shadows.is_empty());
    assert!(r.warnings[0].contains("is not on ansible-core's collections path"));
}

#[test]
fn sys_path_scanning_off_hides_the_venv() {
    let t = tempfile::tempdir().unwrap();
    let i = inputs(&[(ENV_SCAN, "false")], None, t.path());
    let venv = t.path().join("venv");
    let r = check(Mode::Warn, &i, t.path(), Dest::Venv(&venv), &HashMap::new());
    assert!(r.warnings[0].contains("collections_scan_sys_path is off"));
    let e = preflight(Mode::Restrictive, &i, t.path(), Dest::Venv(&venv), false).unwrap_err();
    assert!(e.to_string().contains("never looks in a virtualenv"));
}

#[test]
fn restrictive_refuses_any_collection_on_the_path() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let venv = t.path().join("venv");
    let i = inputs(&[], None, &home);
    let ok = preflight(Mode::Restrictive, &i, t.path(), Dest::Venv(&venv), false).unwrap();
    assert!(ok.is_none());
    put(&home.join(".ansible/collections"), "stray.one", "1.0.0");
    let e = preflight(Mode::Restrictive, &i, t.path(), Dest::Venv(&venv), false).unwrap_err();
    let msg = e.to_string();
    assert!(
        msg.contains("1 collection on ansible-core's collections path"),
        "{msg}"
    );
    assert!(msg.contains("stray.one 1.0.0"), "{msg}");
    // Warn and none never block.
    for m in [Mode::Warn, Mode::None] {
        assert!(
            preflight(m, &i, t.path(), Dest::Venv(&venv), false)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn restrictive_skips_the_destination_itself() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("cols");
    put(&dest, "mine.one", "1.0.0");
    let var = dest.display().to_string();
    let i = inputs(&[(ENV_PATH, &var)], None, t.path());
    let r = preflight(
        Mode::Restrictive,
        &i,
        t.path(),
        Dest::CollectionsPath(&dest),
        false,
    );
    assert!(r.unwrap().is_none());
}

#[test]
fn venv_collections_are_read_from_site_packages() {
    let t = tempfile::tempdir().unwrap();
    let site = t.path().join("lib/python3.12/site-packages");
    put(&site, "acme.demo", "1.2.3");
    std::fs::create_dir_all(site.join("ansible_collections/acme/not_a_collection")).unwrap();
    let found = venv_collections(t.path());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].fqcn, "acme.demo");
    assert_eq!(found[0].version.as_deref(), Some("1.2.3"));
}

#[test]
fn galaxy_yml_versions_count_for_checkouts() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("ansible_collections/acme/dev");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("galaxy.yml"),
        "namespace: acme\nname: dev\nversion: 0.1.0\n",
    )
    .unwrap();
    let found = collections_in(&t.path().join("ansible_collections"));
    assert_eq!(found[0].version.as_deref(), Some("0.1.0"));
}
