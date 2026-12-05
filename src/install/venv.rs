//! Installing collection wheels into a Python virtualenv.
//!
//! Every wheel of one run goes to a single `uv pip install` (or
//! `python -m pip install` when uv is not on `PATH`), by file path, so the
//! resolver sees the Python requirements of all collections together and
//! takes the collections only from the given files. The same call carries
//! ansible-core and any `--with` packages, so they resolve together with
//! the collections' requirements.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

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

/// `--installer`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum InstallerChoice {
    /// uv if it is on `PATH`, else pip.
    #[default]
    Auto,
    Uv,
    Pip,
}

/// How to create a missing virtualenv.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Create {
    /// `--python`: a version (`3.12`) or an interpreter (name or path).
    pub python: Option<String>,
    /// `--system-site-packages`.
    pub system_site_packages: bool,
}

/// `3.12` / `3.12.4`: a version rather than an interpreter.
pub fn is_version(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.')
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

    pub fn select(choice: InstallerChoice) -> Result<Self> {
        Ok(match choice {
            InstallerChoice::Auto => Self::detect(),
            InstallerChoice::Pip => Self::Pip,
            InstallerChoice::Uv => {
                Self::Uv(runner::which("uv").context("--installer uv: uv is not on PATH")?)
            }
        })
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
pub fn create_command(installer: &Installer, venv: &Path, create: &Create) -> CommandSpec {
    let mut cmd = match installer {
        Installer::Uv(uv) => {
            let cmd = CommandSpec::new(path_str(uv)).args(["venv", "--quiet"]);
            // uv takes a version or an interpreter, and downloads a
            // missing Python version.
            match &create.python {
                Some(py) => cmd.arg("--python").arg(py.clone()),
                None => cmd,
            }
        }
        Installer::Pip => {
            let py = match create.python.as_deref() {
                Some(v) if is_version(v) => format!("python{v}"),
                Some(p) => p.to_owned(),
                None if cfg!(windows) => "python".to_owned(),
                None => "python3".to_owned(),
            };
            CommandSpec::new(py).args(["-m", "venv"])
        }
    };
    if create.system_site_packages {
        cmd = cmd.arg("--system-site-packages");
    }
    cmd.arg(path_str(venv))
}

/// Command that installs `wheels` into the venv with interpreter `python`.
/// `reinstall` names distributions to reinstall even at the same version
/// (`--force`).
pub fn install_command(
    installer: &Installer,
    python: &Path,
    wheels: &[PathBuf],
    reinstall: &[String],
    extra: &[String],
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
        .args(extra.iter().cloned())
}

/// Command that prints the installed version of `package` (`pip show`).
pub fn show_command(installer: &Installer, python: &Path, package: &str) -> CommandSpec {
    match installer {
        Installer::Uv(uv) => CommandSpec::new(path_str(uv))
            .args(["pip", "show", "--python"])
            .arg(path_str(python))
            .arg(package),
        Installer::Pip => CommandSpec::new(path_str(python))
            .args(["-m", "pip", "show"])
            .arg(package),
    }
}

/// `Version:` from `pip show` output.
pub fn parse_show_version(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("Version:"))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Make sure `venv` is a usable virtualenv, creating it when `create` is
/// set and it does not exist. Returns its interpreter.
pub fn prepare(installer: &Installer, venv: &Path, create: bool, how: &Create) -> Result<PathBuf> {
    let py = python(venv);
    if py.exists() {
        super::core::check_python(venv, how.python.as_deref())?;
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
    create_command(installer, venv, how).run()?;
    step.done_with(installer.name());
    if !py.exists() {
        bail!("created {} but found no interpreter in it", venv.display());
    }
    Ok(py)
}
