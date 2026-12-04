//! Hybrid host-vs-container execution engine.
//!
//! The toolchain (`ansible-builder`, `ansible-galaxy`) runs either from the
//! host `PATH` or inside the pinned `apkg-toolchain` image via an
//! unprivileged `podman run --rm`. Commands are described as [`CommandSpec`]
//! values so their construction is unit-testable without Podman.

use std::ffi::OsString;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::config::RuntimeMode;

/// Container engine binary.
pub const PODMAN: &str = "podman";
/// Mount point of the project inside the toolchain container.
pub const WORKSPACE: &str = "/workspace";
/// Environment variable prefix passed through to the toolchain.
pub const PASSTHROUGH_PREFIX: &str = "ANSIBLE_GALAXY_SERVER";

/// A fully described process invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
        }
    }

    pub fn arg(mut self, a: impl Into<String>) -> Self {
        self.args.push(a.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// Shell-like rendering for logs and `--dry-run`.
    pub fn display(&self) -> String {
        std::iter::once(self.program.as_str())
            .chain(self.args.iter().map(String::as_str))
            .map(|a| {
                if a.is_empty() || a.contains(char::is_whitespace) {
                    format!("'{a}'")
                } else {
                    a.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Program plus its subcommand, e.g. `podman build`, for messages.
    pub fn short_name(&self) -> String {
        match self.args.first().filter(|a| !a.starts_with('-')) {
            Some(sub) => format!("{} {sub}", self.program),
            None => self.program.clone(),
        }
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if let Some(dir) = &self.cwd {
            cmd.current_dir(dir);
        }
        cmd
    }

    /// Run and fail on non-zero exit. The child's output goes to
    /// [`crate::ui`]: summarized on the step's spinner, shown in full with
    /// `-v`, and saved to the failure log.
    pub fn run(&self) -> Result<()> {
        self.exec(false).map(|_| ())
    }

    /// Run capturing stdout; stderr goes to [`crate::ui`]. Fail on
    /// non-zero exit.
    pub fn output(&self) -> Result<String> {
        self.exec(true)
    }

    fn exec(&self, capture_stdout: bool) -> Result<String> {
        tracing::info!("$ {}", self.display());
        crate::ui::command(&self.display());
        let mut child = self
            .command()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "failed to start '{}' (is it installed and on PATH?)",
                    self.program
                )
            })?;
        let stderr = child.stderr.take().map(forward_lines);
        let mut captured = Vec::new();
        if let Some(mut out) = child.stdout.take() {
            if capture_stdout {
                out.read_to_end(&mut captured)
                    .context("reading command output")?;
            } else {
                forward_lines(out)
                    .join()
                    .map_err(|_| anyhow::anyhow!("output reader panicked"))?;
            }
        }
        if let Some(t) = stderr {
            t.join()
                .map_err(|_| anyhow::anyhow!("output reader panicked"))?;
        }
        let status = child.wait().context("waiting for command")?;
        if !status.success() {
            // The full command line is in the log; name just the tool.
            bail!("{} failed ({status})", self.short_name());
        }
        Ok(String::from_utf8_lossy(&captured).into_owned())
    }

    /// Run capturing stdout+stderr; report success instead of failing.
    /// `None` if the program could not be started.
    pub fn probe(&self) -> Option<(bool, String)> {
        let out = self.command().stdin(Stdio::null()).output().ok()?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Some((out.status.success(), text))
    }
}

/// Send each line read from `pipe` to [`crate::ui::output_line`] on a
/// background thread. Invalid UTF-8 is replaced rather than dropped.
fn forward_lines<R: std::io::Read + Send + 'static>(pipe: R) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    crate::ui::output_line(line.trim_end_matches(['\n', '\r']));
                }
            }
        }
    })
}

/// Host properties that change how containers are invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostFacts {
    pub linux: bool,
    pub selinux_enforcing: bool,
    pub rootless: bool,
}

impl HostFacts {
    /// Inspect the current host.
    pub fn detect() -> Self {
        let linux = cfg!(target_os = "linux");
        let selinux_enforcing = linux
            && std::fs::read_to_string("/sys/fs/selinux/enforce")
                .map(|s| s.trim() == "1")
                .unwrap_or(false);
        Self {
            linux,
            selinux_enforcing,
            rootless: current_uid().is_some_and(|uid| uid != 0),
        }
    }

    /// Volume option suffix: `:Z` relabels for SELinux; omitted elsewhere.
    pub fn volume_suffix(&self, read_only: bool) -> String {
        match (read_only, self.selinux_enforcing) {
            (true, true) => ":ro,Z".into(),
            (true, false) => ":ro".into(),
            (false, true) => ":Z".into(),
            (false, false) => String::new(),
        }
    }
}

#[cfg(unix)]
fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    // /proc/self is owned by the effective uid on Linux; elsewhere the home
    // directory owner is a good proxy.
    std::fs::metadata("/proc/self")
        .ok()
        .or_else(|| std::fs::metadata(std::env::var_os("HOME")?).ok())
        .map(|m| m.uid())
}

#[cfg(not(unix))]
fn current_uid() -> Option<u32> {
    None
}

/// Find `program` on `PATH`.
pub fn which(program: &str) -> Option<PathBuf> {
    which_in(program, std::env::var_os("PATH"))
}

fn which_in(program: &str, path: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path?)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Where the toolchain runs, after resolving `auto`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Toolchain {
    Host,
    Container { image: String, facts: HostFacts },
}

impl Toolchain {
    /// Resolve the runtime mode for `tool`; `on_path` reports whether a tool
    /// exists on the host `PATH`.
    pub fn resolve(
        mode: RuntimeMode,
        image: &str,
        tool: &str,
        facts: HostFacts,
        on_path: impl Fn(&str) -> bool,
    ) -> Result<Self> {
        let container = || Self::Container {
            image: image.to_owned(),
            facts,
        };
        match mode {
            RuntimeMode::Host if on_path(tool) => Ok(Self::Host),
            RuntimeMode::Host => bail!("--runtime host: '{tool}' is not on PATH"),
            RuntimeMode::Container => Ok(container()),
            RuntimeMode::Auto if on_path(tool) => Ok(Self::Host),
            RuntimeMode::Auto => Ok(container()),
        }
    }

    pub fn is_container(&self) -> bool {
        matches!(self, Self::Container { .. })
    }

    /// Build the invocation of `tool args...` with `workspace` as working
    /// directory. Paths in `args` must be relative to `workspace`.
    pub fn command(
        &self,
        workspace: &Path,
        tool: &str,
        args: &[String],
        env_names: &[String],
    ) -> CommandSpec {
        match self {
            Self::Host => CommandSpec::new(tool)
                .args(args.iter().cloned())
                .cwd(workspace),
            Self::Container { image, facts } => {
                let mut spec = CommandSpec::new(PODMAN).args(["run", "--rm"]);
                if facts.linux && facts.rootless {
                    spec = spec.arg("--userns=keep-id");
                }
                spec = spec
                    .arg("-v")
                    .arg(format!(
                        "{}:{WORKSPACE}{}",
                        workspace.display(),
                        facts.volume_suffix(false)
                    ))
                    .args(["-w", WORKSPACE]);
                // `-e NAME` without a value copies it from our environment,
                // so secrets never appear on the command line.
                for name in env_names {
                    spec = spec.arg("-e").arg(name.clone());
                }
                spec.arg(image.clone()).arg(tool).args(args.iter().cloned())
            }
        }
    }
}

/// Names of environment variables to pass through to the toolchain.
pub fn passthrough_env() -> Vec<String> {
    passthrough_from(std::env::vars_os().map(|(k, _)| k))
}

fn passthrough_from(keys: impl Iterator<Item = OsString>) -> Vec<String> {
    let mut names: Vec<String> = keys
        .filter_map(|k| k.into_string().ok())
        .filter(|k| k.starts_with(PASSTHROUGH_PREFIX))
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        let s = CommandSpec::new("podman").args(["build", "-t", "x"]);
        assert_eq!(s.short_name(), "podman build");
        let s = CommandSpec::new("podman").args(["--remote", "push"]);
        assert_eq!(s.short_name(), "podman");
    }

    const LINUX_SELINUX: HostFacts = HostFacts {
        linux: true,
        selinux_enforcing: true,
        rootless: true,
    };

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn auto_prefers_host_tools() {
        let t = Toolchain::resolve(
            RuntimeMode::Auto,
            "img",
            "ansible-galaxy",
            LINUX_SELINUX,
            |_| true,
        )
        .unwrap();
        assert_eq!(t, Toolchain::Host);
        let t = Toolchain::resolve(
            RuntimeMode::Auto,
            "img",
            "ansible-galaxy",
            LINUX_SELINUX,
            |_| false,
        )
        .unwrap();
        assert!(t.is_container());
    }

    #[test]
    fn explicit_modes() {
        assert!(
            Toolchain::resolve(RuntimeMode::Host, "i", "x", HostFacts::default(), |_| false)
                .is_err()
        );
        let t = Toolchain::resolve(
            RuntimeMode::Container,
            "i",
            "x",
            HostFacts::default(),
            |_| true,
        )
        .unwrap();
        assert!(t.is_container());
    }

    #[test]
    fn container_command_on_rootless_selinux_linux() {
        let t = Toolchain::Container {
            image: "ghcr.io/cidrblock/apkg-toolchain:1".into(),
            facts: LINUX_SELINUX,
        };
        let spec = t.command(
            Path::new("/src/proj"),
            "ansible-galaxy",
            &args(&["collection", "build"]),
            &args(&["ANSIBLE_GALAXY_SERVER_LIST"]),
        );
        assert_eq!(
            spec.display(),
            "podman run --rm --userns=keep-id -v /src/proj:/workspace:Z -w /workspace \
             -e ANSIBLE_GALAXY_SERVER_LIST ghcr.io/cidrblock/apkg-toolchain:1 \
             ansible-galaxy collection build"
        );
    }

    #[test]
    fn container_command_on_macos() {
        let t = Toolchain::Container {
            image: "img".into(),
            facts: HostFacts {
                linux: false,
                selinux_enforcing: false,
                rootless: true,
            },
        };
        let spec = t.command(Path::new("/Users/me/p"), "ansible-builder", &[], &[]);
        assert_eq!(
            spec.display(),
            "podman run --rm -v /Users/me/p:/workspace -w /workspace img ansible-builder"
        );
    }

    #[test]
    fn host_command_runs_in_workspace() {
        let spec = Toolchain::Host.command(
            Path::new("/p"),
            "ansible-galaxy",
            &args(&["--version"]),
            &[],
        );
        assert_eq!(spec.program, "ansible-galaxy");
        assert_eq!(spec.cwd.as_deref(), Some(Path::new("/p")));
    }

    #[test]
    fn volume_suffixes() {
        let plain = HostFacts::default();
        assert_eq!(plain.volume_suffix(true), ":ro");
        assert_eq!(LINUX_SELINUX.volume_suffix(true), ":ro,Z");
        assert_eq!(plain.volume_suffix(false), "");
    }

    #[test]
    fn passthrough_filters_and_sorts() {
        let keys = [
            "PATH",
            "ANSIBLE_GALAXY_SERVER_X_TOKEN",
            "ANSIBLE_GALAXY_SERVER_LIST",
            "HOME",
        ]
        .into_iter()
        .map(OsString::from);
        assert_eq!(
            passthrough_from(keys),
            vec![
                "ANSIBLE_GALAXY_SERVER_LIST",
                "ANSIBLE_GALAXY_SERVER_X_TOKEN"
            ]
        );
    }

    #[test]
    fn which_finds_executables_only() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("tool");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        assert_eq!(which_in("tool", Some(dir.path().into())), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(which_in("tool", Some(dir.path().into())), Some(exe));
        }
        assert_eq!(which_in("tool", None), None);
    }

    #[test]
    fn spec_display_quotes_spaces() {
        let s = CommandSpec::new("echo").args(["a b", ""]);
        assert_eq!(s.display(), "echo 'a b' ''");
    }

    #[test]
    fn spec_probe_and_output() {
        let ok = CommandSpec::new("sh").args(["-c", "echo hi"]);
        assert_eq!(ok.output().unwrap(), "hi\n");
        assert!(ok.probe().unwrap().0);
        let bad = CommandSpec::new("sh").args(["-c", "exit 3"]);
        assert!(bad.output().is_err());
        let err = bad.run().unwrap_err().to_string();
        assert!(err.starts_with("sh") && err.contains("failed"), "{err}");
        assert!(
            CommandSpec::new("definitely-not-a-binary-apkg")
                .probe()
                .is_none()
        );
    }
}
