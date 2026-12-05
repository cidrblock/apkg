//! What goes into a virtualenv besides the collections: ansible-core
//! (`--ansible-core`), extra packages (`--with`, `--seed`), and checks on an
//! existing venv's Python (`--python`).

use std::path::Path;

use anyhow::{Result, bail};

use super::venv::is_version;

/// Where ansible-core branches and tags are downloaded from (as ade does).
pub const ANSIBLE_CORE_ARCHIVE: &str = "https://github.com/ansible/ansible/archive";

/// The package `--seed` adds.
pub const SEED: &str = "ansible-dev-tools";

/// The `--ansible-core` value as a requirement; `None` for `none`.
///
/// * `2.19.4`, `2.19.0rc1` → `ansible-core==2.19.4`
/// * `2.19` → `ansible-core==2.19.*` (newest patch release)
/// * `>=2.17,<2.19` → `ansible-core>=2.17,<2.19`
/// * `devel`, `stable-2.18`, `v2.19.0` → that branch or tag from GitHub
/// * `https://...` → `ansible-core @ https://...`
pub fn requirement(raw: &str) -> Result<Option<String>> {
    let raw = raw.trim();
    if raw.is_empty() {
        bail!("--ansible-core: empty value");
    }
    if raw == "none" {
        return Ok(None);
    }
    if raw.starts_with("https://") || raw.starts_with("http://") {
        return Ok(Some(format!("ansible-core @ {raw}")));
    }
    let spec_ok = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "<>=!~.,*".contains(c))
    };
    if raw.starts_with(['<', '>', '=', '!', '~']) {
        let spec = raw.replace(' ', "");
        if !spec_ok(&spec) {
            bail!("--ansible-core: '{raw}' is not a version specifier");
        }
        return Ok(Some(format!("ansible-core{spec}")));
    }
    if raw.starts_with(|c: char| c.is_ascii_digit()) && spec_ok(raw) {
        let minor_only = is_version(raw) && raw.matches('.').count() == 1;
        let suffix = if minor_only { ".*" } else { "" };
        return Ok(Some(format!("ansible-core=={raw}{suffix}")));
    }
    let ref_ok = raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        && !raw.contains("..")
        && !raw.starts_with(['/', '.', '-']);
    if !ref_ok {
        bail!(
            "--ansible-core: '{raw}' is not a version, specifier, branch, tag or URL \
             (examples: 2.19, '>=2.17', devel, stable-2.18)"
        );
    }
    Ok(Some(format!(
        "ansible-core @ {ANSIBLE_CORE_ARCHIVE}/{raw}.tar.gz"
    )))
}

/// A `--with` value must be a requirement, not an installer option.
pub fn check_with(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('-') {
        bail!("--with: '{raw}' is not a package requirement");
    }
    Ok(raw.to_owned())
}

/// The Python version recorded in a venv's `pyvenv.cfg` (`version` from
/// `python -m venv`, `version_info` from uv).
pub fn venv_python_version(venv: &Path) -> Option<String> {
    let text = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        matches!(k.trim(), "version" | "version_info").then(|| v.trim().to_owned())
    })
}

/// `--python 3.12` against an existing venv: an error when the venv uses
/// another version (`3.12` matches `3.12.4`). Interpreter names and paths
/// are not checked.
pub fn check_python(venv: &Path, wanted: Option<&str>) -> Result<()> {
    let Some(wanted) = wanted.filter(|w| is_version(w)) else {
        return Ok(());
    };
    let Some(have) = venv_python_version(venv) else {
        return Ok(());
    };
    if have != wanted && !have.starts_with(&format!("{wanted}.")) {
        bail!(
            "{} uses Python {have}, not {wanted}; remove it to recreate it, \
             or pass another --venv",
            venv.display()
        );
    }
    Ok(())
}
