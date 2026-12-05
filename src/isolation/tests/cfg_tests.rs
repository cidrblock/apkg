use std::path::Path;

use super::{inputs, put};
use crate::isolation::*;

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn creates_ansible_cfg_for_a_venv() {
    let t = tempfile::tempdir().unwrap();
    let venv = t.path().join(".venv");
    let i = inputs(&[], None, &t.path().join("home"));
    let a = preflight(Mode::Cfg, &i, t.path(), Dest::Venv(&venv), false)
        .unwrap()
        .unwrap();
    assert_eq!(a.action, Action::Created);
    assert_eq!(a.value, ".");
    assert_eq!(
        read(&t.path().join("ansible.cfg")),
        "[defaults]\ncollections_path = .\n"
    );
    assert!(a.to_string().contains("create"), "{a}");

    // Run again: nothing to change.
    let cfg = t.path().join("ansible.cfg");
    let i = inputs(&[], Some((&cfg, &read(&cfg))), &t.path().join("home"));
    let a = preflight(Mode::Cfg, &i, t.path(), Dest::Venv(&venv), false)
        .unwrap()
        .unwrap();
    assert_eq!(a.action, Action::Unchanged);
}

#[test]
fn copies_the_config_in_effect_when_creating() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let user_cfg = home.join(".ansible.cfg");
    let text = "[galaxy]\nserver_list = hub\n\n[galaxy_server.hub]\nurl = https://hub\n";
    std::fs::write(&user_cfg, text).unwrap();
    let work = t.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let i = inputs(&[], Some((&user_cfg, text)), &home);
    let a = preflight(Mode::Cfg, &i, &work, Dest::Venv(&work.join(".venv")), false)
        .unwrap()
        .unwrap();
    assert_eq!(a.copied_from.as_deref(), Some(user_cfg.as_path()));
    let written = read(&work.join("ansible.cfg"));
    assert!(
        written.starts_with("[defaults]\ncollections_path = .\n\n[galaxy]"),
        "{written}"
    );
    assert!(written.contains("url = https://hub"));
    assert_eq!(read(&user_cfg), text, "the user's file is untouched");
}

#[test]
fn updates_an_existing_file_and_uses_the_p_directory() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("ansible.cfg");
    let text = "# mine\n[defaults]\ncollections_path = ~/.ansible/collections\n";
    std::fs::write(&cfg, text).unwrap();
    let i = inputs(&[], Some((&cfg, text)), t.path());
    let dest = t.path().join("collections");
    let a = preflight(Mode::Cfg, &i, t.path(), Dest::CollectionsPath(&dest), false)
        .unwrap()
        .unwrap();
    assert_eq!(a.action, Action::Updated);
    assert_eq!(
        read(&cfg),
        "# mine\n[defaults]\ncollections_path = collections\n"
    );
}

#[test]
fn dry_run_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let i = inputs(&[], None, t.path());
    let a = preflight(Mode::Cfg, &i, t.path(), Dest::Venv(t.path()), true)
        .unwrap()
        .unwrap();
    assert!(a.dry_run);
    assert!(a.to_string().starts_with("would create"));
    assert!(!t.path().join("ansible.cfg").exists());
}

#[test]
fn refuses_when_ansible_cfg_would_not_be_read() {
    let t = tempfile::tempdir().unwrap();
    let venv = t.path().join(".venv");
    for env in [
        ("ANSIBLE_COLLECTIONS_PATH", "/x"),
        ("ANSIBLE_CONFIG", "/etc/ansible/ansible.cfg"),
    ] {
        let i = inputs(&[env], None, t.path());
        let e = preflight(Mode::Cfg, &i, t.path(), Dest::Venv(&venv), false).unwrap_err();
        assert!(e.to_string().contains(env.0), "{e}");
    }
    // ANSIBLE_CONFIG naming ./ansible.cfg itself is fine.
    let own = t.path().join("ansible.cfg").display().to_string();
    let i = inputs(&[("ANSIBLE_CONFIG", &own)], None, t.path());
    assert!(preflight(Mode::Cfg, &i, t.path(), Dest::Venv(&venv), false).is_ok());
}

#[cfg(unix)]
#[test]
fn refuses_a_world_writable_directory() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let i = inputs(&[], None, t.path());
    let e = preflight(Mode::Cfg, &i, t.path(), Dest::Venv(t.path()), false).unwrap_err();
    assert!(e.to_string().contains("world-writable"));
}

#[test]
fn after_cfg_nothing_shadows() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    put(&home.join(".ansible/collections"), "cisco.ios", "9.0.0");
    let cfg = t.path().join("ansible.cfg");
    let text = "[defaults]\ncollections_path = .\n";
    let i = inputs(&[], Some((&cfg, text)), &home);
    let ours = [("cisco.ios".to_owned(), "11.0.0".to_owned())].into();
    let r = check(
        Mode::Cfg,
        &i,
        t.path(),
        Dest::Venv(&t.path().join(".venv")),
        &ours,
    );
    assert!(r.shadows.is_empty(), "{r:?}");
}

#[test]
fn edit_keeps_everything_else() {
    // No [defaults] section: added at the top.
    assert_eq!(
        set_collections_path("[galaxy]\nserver = x", "."),
        "[defaults]\ncollections_path = .\n\n[galaxy]\nserver = x\n"
    );
    // Both keys replaced, continuation lines dropped, comments kept, other
    // sections untouched.
    let text = "[defaults]\n# keep\ncollections_paths = /a:\n  /b\nforks = 5\n\
                collections_path: /c\n[other]\ncollections_path = /keep\n";
    assert_eq!(
        set_collections_path(text, "."),
        "[defaults]\n# keep\ncollections_path = .\nforks = 5\n[other]\ncollections_path = /keep\n"
    );
    // Key absent: inserted right after the header.
    assert_eq!(
        set_collections_path("[defaults]\nforks = 5\n[x]\na = b\n", "cols"),
        "[defaults]\ncollections_path = cols\nforks = 5\n[x]\na = b\n"
    );
}
