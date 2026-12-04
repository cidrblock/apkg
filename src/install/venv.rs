//! Installing collection wheels into a Python virtualenv.
//!
//! Every wheel of one run goes to a single `uv pip install` (or
//! `python -m pip install` when uv is not on `PATH`), by file path, so the
//! resolver sees the Python requirements of all collections together and
//! takes the collections only from the given files.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::runner::{self, CommandSpec};

/// The virtualenv to use when no destination flag is given:
/// `$VIRTUAL_ENV`, else `./.venv` if it exists.
pub fn default_venv(virtual_env: Option<&str>, cwd: &Path) -> Option<PathBuf> {
    if let Some(v) = virtual_env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    let local = cwd.join(".venv");
    local.is_dir().then_some(local)
}

/// The virtualenv's interpreter.
pub fn python(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    }
}

/// Which tool installs the wheels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installer {
    /// `uv` at this path.
    Uv(PathBuf),
    /// The venv's own pip.
    Pip,
}

impl Installer {
    pub fn detect() -> Self {
        runner::which("uv").map_or(Self::Pip, Self::Uv)
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Uv(_) => "uv",
            Self::Pip => "pip",
        }
    }
}

fn path_str(p: &Path) -> String {
    p.display().to_string()
}

/// Command that creates `venv`.
pub fn create_command(installer: &Installer, venv: &Path) -> CommandSpec {
    match installer {
        Installer::Uv(uv) => CommandSpec::new(path_str(uv))
            .args(["venv", "--quiet"])
            .arg(path_str(venv)),
        Installer::Pip => {
            let py = if cfg!(windows) { "python" } else { "python3" };
            CommandSpec::new(py)
                .args(["-m", "venv"])
                .arg(path_str(venv))
        }
    }
}

/// Command that installs `wheels` into the venv with interpreter `python`.
/// `reinstall` names distributions to reinstall even at the same version
/// (`--force`).
pub fn install_command(
    installer: &Installer,
    python: &Path,
    wheels: &[PathBuf],
    reinstall: &[String],
) -> CommandSpec {
    let mut cmd = match installer {
        Installer::Uv(uv) => CommandSpec::new(path_str(uv))
            .args(["pip", "install", "--python"])
            .arg(path_str(python)),
        Installer::Pip => CommandSpec::new(path_str(python)).args(["-m", "pip", "install"]),
    };
    match installer {
        Installer::Uv(_) => {
            for name in reinstall {
                cmd = cmd.arg("--reinstall-package").arg(name.clone());
            }
        }
        // pip has no per-package reinstall; this also reinstalls the
        // Python requirements.
        Installer::Pip if !reinstall.is_empty() => cmd = cmd.arg("--force-reinstall"),
        Installer::Pip => {}
    }
    cmd.args(wheels.iter().map(|w| path_str(w)))
}

/// Make sure `venv` is a usable virtualenv, creating it when `create` is
/// set and it does not exist. Returns its interpreter.
pub fn prepare(installer: &Installer, venv: &Path, create: bool) -> Result<PathBuf> {
    let py = python(venv);
    if py.exists() {
        return Ok(py);
    }
    if venv.exists() {
        bail!(
            "{} is not a virtualenv (no {})",
            venv.display(),
            py.strip_prefix(venv).unwrap_or(&py).display()
        );
    }
    if !create {
        bail!("virtualenv {} does not exist", venv.display());
    }
    let step = crate::ui::step(format!("Creating virtualenv {}", venv.display()));
    create_command(installer, venv).run()?;
    step.done_with(installer.name());
    if !py.exists() {
        bail!("created {} but found no interpreter in it", venv.display());
    }
    Ok(py)
}
