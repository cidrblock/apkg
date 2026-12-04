//! `apkg doctor`: environment and credential preflight checks.

use std::fmt;

use serde::Serialize;

use crate::auth::{self, AuthSource};
use crate::config::Registry;
use crate::oci::OciClient;
use crate::runner::{self, CommandSpec, PODMAN};

/// Outcome of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

impl Check {
    fn new(name: &str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status,
            detail: detail.into(),
        }
    }
}

/// All checks, in the order they ran.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
}

impl DoctorReport {
    pub fn failed(&self) -> bool {
        self.checks.iter().any(|c| c.status == Status::Fail)
    }
}

impl fmt::Display for DoctorReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in &self.checks {
            let mark = match c.status {
                Status::Ok => "ok  ",
                Status::Warn => "warn",
                Status::Fail => "FAIL",
            };
            writeln!(f, "[{mark}] {:<10} {}", c.name, c.detail)?;
        }
        Ok(())
    }
}

/// Run every check. Registry checks are skipped when `registry` is `None`.
pub async fn run(toolchain_image: &str, registry: Option<&Registry>) -> DoctorReport {
    let mut checks = Vec::new();
    let host_tools = host_tools_check();
    let host_ok = host_tools.status == Status::Ok;
    let podman = podman_check(host_ok);
    let podman_ok = podman.status == Status::Ok;
    checks.push(podman);
    if podman_ok {
        checks.push(rootless_check());
        checks.push(toolchain_image_check(toolchain_image, host_ok));
    }
    checks.push(host_tools);
    checks.extend(registry_checks(registry).await);
    DoctorReport { checks }
}

fn podman_check(host_tools: bool) -> Check {
    match CommandSpec::new(PODMAN).arg("--version").probe() {
        Some((true, out)) => Check::new("podman", Status::Ok, out.trim()),
        _ if host_tools => Check::new(
            "podman",
            Status::Warn,
            "not found: collections can build with host tools, EEs need podman",
        ),
        _ => Check::new(
            "podman",
            Status::Fail,
            "not found: required for EE builds and the toolchain container",
        ),
    }
}

fn rootless_check() -> Check {
    let info = CommandSpec::new(PODMAN)
        .args(["info", "--format", "{{.Host.Security.Rootless}}"])
        .probe();
    let rootless = matches!(&info, Some((true, out)) if out.trim() == "true");
    if !rootless {
        return Check::new(
            "rootless",
            Status::Warn,
            "podman is running rootful; generated files may be owned by root",
        );
    }
    if !cfg!(target_os = "linux") {
        return Check::new("rootless", Status::Ok, "rootless podman machine");
    }
    let user = std::env::var("USER").unwrap_or_default();
    let subuid = std::fs::read_to_string("/etc/subuid").unwrap_or_default();
    if has_subid(&subuid, &user, current_uid_string().as_deref()) {
        Check::new(
            "rootless",
            Status::Ok,
            format!("rootless, subuid range for {user}"),
        )
    } else {
        Check::new(
            "rootless",
            Status::Warn,
            format!("no /etc/subuid entry for '{user}'; --userns=keep-id may fail"),
        )
    }
}

/// Whether a subordinate-id file grants `user` (by name or uid) a range.
pub fn has_subid(text: &str, user: &str, uid: Option<&str>) -> bool {
    text.lines().any(|line| {
        let mut parts = line.trim().split(':');
        let owner = parts.next().unwrap_or("");
        let count = parts
            .nth(1)
            .and_then(|c| c.parse::<u64>().ok())
            .unwrap_or(0);
        count > 0 && !owner.is_empty() && (owner == user || Some(owner) == uid)
    })
}

#[cfg(unix)]
fn current_uid_string() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self")
        .ok()
        .map(|m| m.uid().to_string())
}

#[cfg(not(unix))]
fn current_uid_string() -> Option<String> {
    None
}

fn toolchain_image_check(image: &str, host_tools: bool) -> Check {
    let present = matches!(
        CommandSpec::new(PODMAN)
            .args(["image", "exists", image])
            .probe(),
        Some((true, _))
    );
    match (present, host_tools) {
        (true, _) => Check::new("toolchain", Status::Ok, format!("{image} present")),
        (false, true) => Check::new(
            "toolchain",
            Status::Ok,
            format!("{image} not pulled; not needed while host tools are on PATH"),
        ),
        (false, false) => Check::new(
            "toolchain",
            Status::Warn,
            format!("{image} not pulled yet; it is pulled on first use"),
        ),
    }
}

fn host_tools_check() -> Check {
    let missing: Vec<&str> = ["ansible-builder", "ansible-galaxy"]
        .into_iter()
        .filter(|t| runner::which(t).is_none())
        .collect();
    if missing.is_empty() {
        Check::new(
            "host tools",
            Status::Ok,
            "ansible-builder and ansible-galaxy on PATH (runtime auto uses the host)",
        )
    } else {
        Check::new(
            "host tools",
            Status::Warn,
            format!(
                "{} not on PATH (runtime auto uses the toolchain container)",
                missing.join(", ")
            ),
        )
    }
}

async fn registry_checks(registry: Option<&Registry>) -> Vec<Check> {
    let Some(registry) = registry else {
        return vec![Check::new(
            "registry",
            Status::Warn,
            "none configured (--registry, APKG_REGISTRY or apkg.toml); skipped",
        )];
    };
    let mut out = Vec::new();
    match auth::resolve(&registry.host) {
        Ok(c) if c.source == AuthSource::Anonymous => out.push(Check::new(
            "auth",
            Status::Warn,
            format!(
                "no credentials for {}; anonymous access only",
                registry.host
            ),
        )),
        Ok(c) => out.push(Check::new(
            "auth",
            Status::Ok,
            format!("{} credentials from {}", registry.host, c.source),
        )),
        Err(e) => {
            out.push(Check::new("auth", Status::Fail, format!("{e:#}")));
            return out;
        }
    }
    let reachable = match OciClient::new(registry) {
        Ok(client) => client.check("apkg-doctor").await,
        Err(e) => Err(e),
    };
    out.push(match reachable {
        Ok(()) => Check::new(
            "registry",
            Status::Ok,
            format!("{} reachable, credentials accepted", registry.host),
        ),
        Err(e) => Check::new("registry", Status::Fail, format!("{e:#}")),
    });
    out
}

#[cfg(test)]
mod tests;
