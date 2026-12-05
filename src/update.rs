//! `apkg self-update`: replace the running binary with a GitHub release.
//!
//! 1. Ask the GitHub API for the latest release (or `v<VERSION>`).
//! 2. Pick the asset built for this binary's target triple,
//!    `apkg-<version>-<target>.tar.gz`, and its `.sha256` file.
//! 3. Download both, check the digest, unpack `apkg`.
//! 4. Run the new binary with `--version` before anything on disk changes.
//! 5. Swap it in with `self-replace` (atomic rename in the same directory).
//!
//! `APKG_UPDATE_REPO` / `APKG_UPDATE_API` override the source, for forks,
//! mirrors and tests. [`prompt`] offers the same update on interactive runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use console::style;
use semver::Version;
use serde::Serialize;

pub mod prompt;
pub mod pypi;
mod release;
mod swap;

pub use release::{Asset, Release, archive_stem, extract_binary, parse_checksum, verify};
pub use swap::install;

pub const DEFAULT_REPO: &str = "cidrblock/apkg";
pub const DEFAULT_API: &str = "https://api.github.com";
pub const ENV_REPO: &str = "APKG_UPDATE_REPO";
pub const ENV_API: &str = "APKG_UPDATE_API";
/// The target triple this binary was built for (set by build.rs).
pub const TARGET: &str = env!("APKG_TARGET");
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Where releases come from.
#[derive(Debug, Clone)]
pub struct Source {
    pub api: String,
    pub repo: String,
    /// Optional, only to raise GitHub's anonymous rate limit.
    pub token: Option<String>,
}

impl Source {
    pub fn from_env() -> Self {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            api: get(ENV_API)
                .unwrap_or_else(|| DEFAULT_API.into())
                .trim_end_matches('/')
                .into(),
            repo: get(ENV_REPO).unwrap_or_else(|| DEFAULT_REPO.into()),
            token: get("GH_TOKEN").or_else(|| get("GITHUB_TOKEN")),
        }
    }

    /// One release by tag, or the most recent page of releases.
    ///
    /// Not `/releases/latest`: GitHub leaves out releases marked
    /// "pre-release", and every 0.x apkg release is marked that way. apkg
    /// picks the newest itself ([`newest`]).
    pub fn release_url(&self, version: Option<&Version>) -> String {
        match version {
            Some(v) => format!("{}/repos/{}/releases/tags/v{v}", self.api, self.repo),
            None => format!("{}/repos/{}/releases?per_page=50", self.api, self.repo),
        }
    }
}

/// The highest stable version among `releases`: drafts, tags that are not
/// versions, and SemVer pre-releases (`1.0.0-rc.1`) are skipped. GitHub's
/// "pre-release" checkbox is ignored (see [`Source::release_url`]).
pub fn newest(releases: Vec<Release>) -> Option<Release> {
    releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            r.version()
                .ok()
                .filter(|v| v.pre.is_empty())
                .map(|v| (v, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

/// What the user asked for.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// Install exactly this version (may be older); else the latest release.
    pub version: Option<Version>,
    /// Report only.
    pub check: bool,
    /// Reinstall even when already at that version.
    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    UpToDate,
    /// `--check`: another version would be installed.
    Available,
    Updated,
}

/// Decide what to do, given the running and the offered version.
pub fn plan(current: &Version, offered: &Version, req: &Request) -> Outcome {
    let wanted = req.force
        || match req.version {
            // An explicit version may be a downgrade.
            Some(_) => offered != current,
            None => offered > current,
        };
    match (wanted, req.check) {
        (false, _) => Outcome::UpToDate,
        (true, true) => Outcome::Available,
        (true, false) => Outcome::Updated,
    }
}

/// What `self-update` found or did.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateReport {
    pub current: String,
    pub latest: String,
    pub target: String,
    /// The binary that was (or would be) replaced.
    pub path: PathBuf,
    pub release_url: String,
    pub outcome: Outcome,
}

impl std::fmt::Display for UpdateReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (mark, msg) = match self.outcome {
            Outcome::UpToDate => (
                style("✔").for_stdout().green().bold(),
                format!("apkg {} is up to date", self.current),
            ),
            Outcome::Available => (
                style("!").for_stdout().yellow().bold(),
                format!(
                    "apkg {} is available (running {}); run `apkg self-update`",
                    self.latest, self.current
                ),
            ),
            Outcome::Updated => (
                style("✔").for_stdout().green().bold(),
                format!(
                    "apkg {} → {} ({})",
                    self.current,
                    self.latest,
                    self.path.display()
                ),
            ),
        };
        writeln!(f, "{mark} {msg}")
    }
}

fn client(source: &Source, timeout: Option<Duration>) -> Result<reqwest::Client> {
    crate::oci::install_crypto_provider();
    use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    if let Some(token) = &source.token {
        let mut v = HeaderValue::from_str(&format!("Bearer {token}"))
            .context("GH_TOKEN is not a valid header value")?;
        v.set_sensitive(true);
        headers.insert(AUTHORIZATION, v);
    }
    let mut b = reqwest::Client::builder()
        .user_agent(concat!("apkg/", env!("CARGO_PKG_VERSION")))
        .default_headers(headers);
    if let Some(t) = timeout {
        b = b.timeout(t);
    }
    Ok(b.build()?)
}

/// The newest stable release, if it has a build for this platform.
pub async fn latest(source: &Source, timeout: Option<Duration>) -> Result<Release> {
    let http = client(source, timeout)?;
    let all: Vec<Release> = get(&http, &source.release_url(None))
        .await?
        .json()
        .await
        .context("reading release metadata")?;
    let release = newest(all).with_context(|| format!("{} has no releases", source.repo))?;
    release.assets_for(TARGET)?;
    Ok(release)
}

async fn get(http: &reqwest::Client, url: &str) -> Result<reqwest::Response> {
    let resp = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("GET {url}: HTTP {status}");
    }
    Ok(resp)
}

/// Look up, and unless `req.check`, install a release over `exe`.
pub async fn run(source: &Source, req: &Request, exe: &Path) -> Result<UpdateReport> {
    let current = Version::parse(CURRENT)?;
    let http = client(source, None)?;
    let what = match &req.version {
        Some(v) => format!("release v{v} of {}", source.repo),
        None => format!("the latest release of {}", source.repo),
    };
    let resp = get(&http, &source.release_url(req.version.as_ref()))
        .await
        .with_context(|| format!("looking up {what}"))?;
    let release: Release = if req.version.is_some() {
        resp.json().await.context("reading release metadata")?
    } else {
        let all: Vec<Release> = resp.json().await.context("reading release metadata")?;
        newest(all).with_context(|| format!("{} has no releases", source.repo))?
    };
    let offered = release.version()?;
    let mut report = UpdateReport {
        current: current.to_string(),
        latest: offered.to_string(),
        target: TARGET.into(),
        path: exe.to_path_buf(),
        release_url: release.html_url.clone(),
        outcome: plan(&current, &offered, req),
    };
    if report.outcome == Outcome::UpToDate {
        return Ok(report);
    }
    // Before --check reports "available", make sure there is a build here.
    let (archive, checksum, build) = release.assets_for(TARGET)?;
    if report.outcome == Outcome::Available {
        return Ok(report);
    }

    let step = crate::ui::step(format!("Downloading apkg {offered} ({build})"));
    let sums = get(&http, &checksum.browser_download_url)
        .await?
        .text()
        .await?;
    let expected = parse_checksum(&sums)?;
    let bytes = get(&http, &archive.browser_download_url)
        .await?
        .bytes()
        .await?;
    verify(&bytes, &expected)?;
    let binary = extract_binary(&bytes, &archive_stem(&offered, &build))?;
    step.done();

    let step = crate::ui::step(format!("Replacing {}", exe.display()));
    install(&binary, exe, &offered)?;
    step.done();
    report.outcome = Outcome::Updated;
    Ok(report)
}

#[cfg(test)]
mod tests;
