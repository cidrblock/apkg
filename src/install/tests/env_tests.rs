//! `--ansible-core`, `--with`, `--python`, venv creation and the bindep
//! check helpers.

use std::path::{Path, PathBuf};

use crate::install::core;
use crate::install::system;
use crate::install::venv::{self, Create, Installer};

#[test]
fn ansible_core_requirements() {
    let r = |s: &str| core::requirement(s).unwrap();
    assert_eq!(r("2.19.4").as_deref(), Some("ansible-core==2.19.4"));
    assert_eq!(r("2.19.0rc1").as_deref(), Some("ansible-core==2.19.0rc1"));
    assert_eq!(r("2.19").as_deref(), Some("ansible-core==2.19.*"));
    assert_eq!(
        r(">=2.17, <2.19").as_deref(),
        Some("ansible-core>=2.17,<2.19")
    );
    assert_eq!(
        r("devel").as_deref(),
        Some("ansible-core @ https://github.com/ansible/ansible/archive/devel.tar.gz")
    );
    assert_eq!(
        r("stable-2.18").as_deref(),
        Some("ansible-core @ https://github.com/ansible/ansible/archive/stable-2.18.tar.gz")
    );
    assert_eq!(
        r("https://example.invalid/core.tar.gz").as_deref(),
        Some("ansible-core @ https://example.invalid/core.tar.gz")
    );
    assert_eq!(r("none"), None);
    for bad in ["", "--index-url=x", "../x", "a b", ">=2.17;rm"] {
        assert!(core::requirement(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn with_values() {
    assert_eq!(core::check_with(" jmespath>=1 ").unwrap(), "jmespath>=1");
    assert!(core::check_with("--extra-index-url=x").is_err());
    assert!(core::check_with("").is_err());
}

#[test]
fn python_version_of_an_existing_venv() {
    let dir = tempfile::tempdir().unwrap();
    let v = dir.path();
    // No pyvenv.cfg: nothing to check against.
    core::check_python(v, Some("3.12")).unwrap();
    std::fs::write(
        v.join("pyvenv.cfg"),
        "home = /usr/bin\nversion_info = 3.12.4\n",
    )
    .unwrap();
    assert_eq!(core::venv_python_version(v).as_deref(), Some("3.12.4"));
    core::check_python(v, Some("3.12")).unwrap();
    core::check_python(v, Some("3.12.4")).unwrap();
    core::check_python(v, None).unwrap();
    // An interpreter path is not compared.
    core::check_python(v, Some("/usr/bin/python3.11")).unwrap();
    let err = core::check_python(v, Some("3.1")).unwrap_err().to_string();
    assert!(err.contains("uses Python 3.12.4, not 3.1"), "{err}");
    std::fs::write(v.join("pyvenv.cfg"), "version = 3.11.2\n").unwrap();
    assert!(core::check_python(v, Some("3.12")).is_err());
}

#[test]
fn create_commands() {
    let uv = Installer::Uv(PathBuf::from("/usr/bin/uv"));
    let c = Create {
        python: Some("3.12".into()),
        system_site_packages: true,
    };
    assert_eq!(
        venv::create_command(&uv, Path::new("/v"), &c).display(),
        "/usr/bin/uv venv --quiet --python 3.12 --system-site-packages /v"
    );
    assert_eq!(
        venv::create_command(&Installer::Pip, Path::new("/v"), &c).display(),
        "python3.12 -m venv --system-site-packages /v"
    );
    let path = Create {
        python: Some("/opt/py/bin/python3".into()),
        system_site_packages: false,
    };
    assert_eq!(
        venv::create_command(&Installer::Pip, Path::new("/v"), &path).display(),
        "/opt/py/bin/python3 -m venv /v"
    );
}

#[test]
fn extra_requirements_follow_the_wheels() {
    let uv = Installer::Uv(PathBuf::from("/usr/bin/uv"));
    let cmd = venv::install_command(
        &uv,
        Path::new("/v/bin/python"),
        &[PathBuf::from("/c/a.whl")],
        &[],
        &["ansible-core==2.19.*".into(), "ansible-dev-tools".into()],
    );
    assert_eq!(
        cmd.display(),
        "/usr/bin/uv pip install --python /v/bin/python /c/a.whl \
         ansible-core==2.19.* ansible-dev-tools"
    );
}

#[test]
fn show_output() {
    let text = "Name: ansible-core\nVersion: 2.19.4\nLocation: /v/lib\n";
    assert_eq!(venv::parse_show_version(text).as_deref(), Some("2.19.4"));
    assert_eq!(venv::parse_show_version("WARNING: not found\n"), None);
}

#[test]
fn bindep_output() {
    assert_eq!(
        system::parse_missing("gcc\nlibssh-devel\n\n"),
        ["gcc", "libssh-devel"]
    );
    assert!(system::parse_missing("error: some failure here\n").is_empty());
}
