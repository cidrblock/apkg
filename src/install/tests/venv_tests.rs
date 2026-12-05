use std::path::{Path, PathBuf};

use crate::install::venv::{self, Installer};

#[test]
fn default_venv() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(venv::default_venv(None, dir.path()), None);
    assert_eq!(venv::default_venv(Some(""), dir.path()), None);
    std::fs::create_dir(dir.path().join(".venv")).unwrap();
    assert_eq!(
        venv::default_venv(None, dir.path()),
        Some(dir.path().join(".venv"))
    );
    assert_eq!(
        venv::default_venv(Some("/opt/env"), dir.path()),
        Some(PathBuf::from("/opt/env")),
        "$VIRTUAL_ENV wins"
    );
}

#[test]
fn install_commands() {
    let uv = Installer::Uv(PathBuf::from("/usr/bin/uv"));
    let py = Path::new("/v/bin/python");
    let wheels = [PathBuf::from("/c/a.whl"), PathBuf::from("/c/b.whl")];
    let reinstall = ["ansible-collection-a".to_owned()];

    assert_eq!(
        venv::install_command(&uv, py, &wheels, &[], &[]).display(),
        "/usr/bin/uv pip install --python /v/bin/python /c/a.whl /c/b.whl"
    );
    assert_eq!(
        venv::install_command(&uv, py, &wheels[..1], &reinstall, &[]).display(),
        "/usr/bin/uv pip install --python /v/bin/python \
         --reinstall-package ansible-collection-a /c/a.whl"
    );
    assert_eq!(
        venv::install_command(&Installer::Pip, py, &wheels[..1], &[], &[]).display(),
        "/v/bin/python -m pip install /c/a.whl"
    );
    assert_eq!(
        venv::install_command(&Installer::Pip, py, &wheels[..1], &reinstall, &[]).display(),
        "/v/bin/python -m pip install --force-reinstall /c/a.whl"
    );
    assert_eq!(
        venv::create_command(&uv, Path::new("/v"), &venv::Create::default()).display(),
        "/usr/bin/uv venv --quiet /v"
    );
    assert_eq!(uv.name(), "uv");
    assert_eq!(Installer::Pip.name(), "pip");
}

#[test]
fn prepare_checks_the_venv() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");
    let err = venv::prepare(&Installer::Pip, &missing, false, &venv::Create::default())
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not exist"), "{err}");

    let plain = dir.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let err = venv::prepare(&Installer::Pip, &plain, true, &venv::Create::default())
        .unwrap_err()
        .to_string();
    assert!(err.contains("is not a virtualenv"), "{err}");

    let ok = dir.path().join("ok");
    let py = venv::python(&ok);
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    assert_eq!(
        venv::prepare(&Installer::Pip, &ok, false, &venv::Create::default()).unwrap(),
        py
    );
}
