//! Shared helpers for integration tests.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Copy fixture `name` into a fresh temporary directory.
pub fn project(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy(&fixtures().join(name), dir.path());
    dir
}

fn copy(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// The apkg binary with the fake toolchain first on PATH and an empty
/// auth configuration, so tests never read the developer's credentials.
pub fn apkg(home: &Path) -> Command {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![fixtures().join("bin")];
    dirs.extend(std::env::split_paths(&path));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_apkg"));
    cmd.env("PATH", std::env::join_paths(dirs).unwrap())
        .env("HOME", home)
        .env_remove("REGISTRY_AUTH_FILE")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("DOCKER_CONFIG")
        .env_remove("APKG_REGISTRY")
        .env_remove("APKG_RUNTIME")
        .env_remove("APKG_TOOLCHAIN_IMAGE")
        .env_remove("RUST_LOG")
        .env_remove("ANSIBLE_CONFIG")
        .env_remove("ANSIBLE_HOME")
        .env_remove("ANSIBLE_GALAXY_SERVER")
        .env_remove("ANSIBLE_GALAXY_SERVER_LIST")
        .env_remove("ANSIBLE_GALAXY_TOKEN_PATH");
    cmd
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Assert success, printing both streams otherwise.
pub fn ok(o: Output) -> Output {
    assert!(
        o.status.success(),
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        o.status,
        stdout(&o),
        stderr(&o)
    );
    o
}

/// Registry for end-to-end tests, from `APKG_TEST_REGISTRY` (plain HTTP).
pub fn test_registry() -> Option<String> {
    std::env::var("APKG_TEST_REGISTRY")
        .ok()
        .filter(|v| !v.is_empty())
}
