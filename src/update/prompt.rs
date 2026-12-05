//! Offering an update on any interactive run.
//!
//! On a terminal, apkg checks GitHub for a newer release (at most once a
//! day, 2 s timeout, so a slow or offline network never holds a command up)
//! and asks `apkg 0.8.0 is available (you have 0.7.0). Update now? [Y/n]`.
//! Yes installs it as `apkg self-update` does, then runs the original
//! command again on the new binary. No skips that version for a day.
//!
//! Never asked: when stdin or stderr is not a terminal, in CI (`CI` set),
//! with `--json`, for `apkg self-update`, or with `APKG_NO_UPDATE_CHECK=1`.
//! A failed check or update never stops the command the user ran.
//! Installed from PyPI (`ansible-apkg`), apkg only says how to update with
//! uv or pip, at most once a day.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};

use super::{CURRENT, Request, Source};

/// Set to anything but `0`/`false` to never check or ask.
pub const ENV_NO_CHECK: &str = "APKG_NO_UPDATE_CHECK";
/// Treat stdin and stderr as a terminal. For tests only.
pub const ENV_ASSUME_TTY: &str = "APKG_UPDATE_ASSUME_TTY";
const STATE_FILE: &str = "update-check.json";
/// Seconds between checks of GitHub.
pub const CHECK_EVERY: u64 = 24 * 3600;
/// Seconds a declined version stays quiet.
pub const SNOOZE: u64 = 24 * 3600;
const TIMEOUT: Duration = Duration::from_secs(2);

/// Remembered between runs, in the cache directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// When GitHub was last asked (Unix seconds).
    pub checked_at: u64,
    /// The newest release with a build for this platform, as of then.
    pub latest: Option<String>,
    /// A version the user said no to, and when.
    pub declined: Option<String>,
    pub declined_at: u64,
}

impl State {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) {
        // Best effort: a read-only cache only means asking GitHub again.
        if let Ok(bytes) = serde_json::to_vec(self) {
            let _ = crate::install::cache::write_atomic(path, &bytes);
        }
    }

    /// Whether to ask GitHub: never asked, a day passed, or the clock
    /// jumped back.
    pub fn check_due(&self, now: u64) -> bool {
        self.checked_at == 0 || self.checked_at > now || now - self.checked_at >= CHECK_EVERY
    }

    /// The version to offer, if any.
    pub fn offer(&self, current: &Version, now: u64) -> Option<Version> {
        let raw = self.latest.as_deref()?;
        let latest = Version::parse(raw).ok()?;
        if latest <= *current {
            return None;
        }
        let snoozed = self.declined.as_deref() == Some(raw)
            && self.declined_at <= now
            && now - self.declined_at < SNOOZE;
        (!snoozed).then_some(latest)
    }
}

/// What decides whether to ask at all.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    pub disabled: bool,
    pub ci: bool,
    pub tty: bool,
    pub json: bool,
    pub self_update: bool,
}

impl Context {
    pub fn detect(json: bool, self_update: bool) -> Self {
        Self {
            disabled: truthy(ENV_NO_CHECK),
            ci: truthy("CI"),
            tty: truthy(ENV_ASSUME_TTY)
                || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal()),
            json,
            self_update,
        }
    }

    pub fn should_ask(&self) -> bool {
        self.tty && !self.disabled && !self.ci && !self.json && !self.self_update
    }
}

fn truthy(var: &str) -> bool {
    std::env::var(var)
        .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false"))
        .unwrap_or(false)
}

/// An answer to "Update now? [Y/n]": Enter means yes.
pub fn is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "" | "y" | "yes"
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
}

/// Check, ask and update. `Some(code)` means the command already ran on
/// the new binary; `None` means carry on with this one.
pub fn maybe_update(json: bool, self_update: bool) -> Option<ExitCode> {
    if !Context::detect(json, self_update).should_ask() {
        return None;
    }
    let current = Version::parse(CURRENT).ok()?;
    let cache = crate::install::cache::Cache::from_env().ok()?;
    let path = cache.root.join(STATE_FILE);
    let mut state = State::load(&path);
    let now = now();
    let source = Source::from_env();
    if state.check_due(now) {
        state.checked_at = now;
        // On failure keep what was known; try again tomorrow.
        if let Ok(r) = runtime()?.block_on(super::latest(&source, Some(TIMEOUT))) {
            state.latest = r.version().ok().map(|v| v.to_string());
        }
        state.save(&path);
    }
    let offered = state.offer(&current, now)?;

    // Installed from PyPI: pip owns the binary. Say how to update, once a
    // day, and carry on.
    if std::env::current_exe().is_ok_and(|e| super::pypi::installed_by_pypi(&e)) {
        eprintln!(
            "apkg {offered} is available (you have {current}). Update with {}.",
            super::pypi::HOW
        );
        state.declined = Some(offered.to_string());
        state.declined_at = now;
        state.save(&path);
        return None;
    }

    eprint!("apkg {offered} is available (you have {current}). Update now? [Y/n] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).ok()?;
    if !is_yes(&answer) {
        state.declined = Some(offered.to_string());
        state.declined_at = now;
        state.save(&path);
        eprintln!("Skipped. `apkg self-update` installs it any time.");
        return None;
    }

    let exe = std::env::current_exe().ok()?;
    let req = Request {
        version: Some(offered.clone()),
        ..Request::default()
    };
    match runtime()?.block_on(super::run(&source, &req, &exe)) {
        Ok(report) => eprint!("{report}"),
        Err(e) => {
            eprintln!(
                "Could not update: {e:#}\nContinuing with apkg {current}; `apkg self-update` retries."
            );
            return None;
        }
    }
    Some(rerun(&exe))
}

/// Run this command again on the updated binary at `exe`.
fn rerun(exe: &Path) -> ExitCode {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env(ENV_NO_CHECK, "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Only returns on failure.
        let e = cmd.exec();
        eprintln!("Updated, but could not run {}: {e}", exe.display());
        ExitCode::FAILURE
    }
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("Updated, but could not run {}: {e}", exe.display());
            ExitCode::FAILURE
        }
    }
}
