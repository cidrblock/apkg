//! HTTP side of the Galaxy v3 API.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::{Mutex, OnceCell};

use super::Server;
use super::auth::{self, Auth, Bearer};

const PAGE: usize = 100;

pub struct Client {
    pub server: Server,
    http: reqwest::Client,
    /// The v3 API base, discovered on first use; ends in `/`.
    v3: OnceCell<Url>,
    bearer: Mutex<Option<Bearer>>,
}

/// One published version: where to download it and its sha256.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct VersionInfo {
    pub version: String,
    pub download_url: String,
    pub artifact: Artifact,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Artifact {
    pub sha256: String,
    #[serde(default)]
    pub filename: String,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    data: Vec<PageItem>,
    #[serde(default)]
    links: Links,
}

#[derive(Deserialize)]
struct PageItem {
    version: String,
}

#[derive(Default, Deserialize)]
struct Links {
    next: Option<String>,
}

#[derive(Deserialize)]
struct UploadResponse {
    task: String,
}

/// An import task's state, as Galaxy and Galaxy NG report it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Task {
    state: String,
    finished_at: Option<String>,
    error: Option<TaskError>,
    messages: Vec<TaskMessage>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TaskError {
    code: Option<String>,
    description: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TaskMessage {
    level: String,
    message: String,
}

/// Outcome of an upload: the import task, and when it was followed to the
/// end, the server's warnings.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Import {
    pub task: String,
    /// `false` with `--no-wait`: uploaded, import not followed.
    pub finished: bool,
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
struct Root {
    available_versions: std::collections::BTreeMap<String, String>,
}

impl Client {
    pub fn new(server: Server) -> Result<Self> {
        crate::oci::install_crypto_provider();
        let http = reqwest::Client::builder()
            .user_agent(concat!("apkg/", env!("CARGO_PKG_VERSION")))
            .timeout(server.timeout)
            .connect_timeout(Duration::from_secs(10))
            .danger_accept_invalid_certs(!server.validate_certs)
            .build()
            .context("building HTTP client")?;
        Ok(Self {
            server,
            http,
            v3: OnceCell::new(),
            bearer: Mutex::new(None),
        })
    }

    pub fn label(&self) -> String {
        format!("galaxy server '{}' ({})", self.server.name, self.server.url)
    }

    async fn auth_header(&self) -> Result<Option<String>> {
        if !matches!(self.server.auth, Auth::Keycloak { .. }) {
            return Ok(self.server.auth.static_header());
        }
        let mut cached = self.bearer.lock().await;
        if let Some(b) = cached.as_ref()
            && Instant::now() < b.refresh_at
        {
            return Ok(Some(b.header.clone()));
        }
        let b = auth::fetch_bearer(&self.http, &self.server.auth)
            .await
            .with_context(|| self.label())?;
        let header = b.header.clone();
        *cached = Some(b);
        Ok(Some(header))
    }

    async fn authed(&self, req: reqwest::RequestBuilder) -> Result<reqwest::RequestBuilder> {
        Ok(match self.auth_header().await? {
            Some(h) => req.header(reqwest::header::AUTHORIZATION, h),
            None => req,
        })
    }

    /// GET with auth; `Ok(None)` on 404. reqwest drops `Authorization` on
    /// redirects to another host (download URLs often redirect to S3).
    async fn send(&self, url: &Url) -> Result<Option<reqwest::Response>> {
        let resp = self
            .authed(self.http.get(url.clone()))
            .await?
            .send()
            .await
            .with_context(|| format!("{}: GET {url}", self.label()))?;
        match resp.status() {
            s if s.is_success() => Ok(Some(resp)),
            StatusCode::NOT_FOUND => Ok(None),
            s @ (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => bail!(
                "{}: {s} for {url}; check the server's token in ansible.cfg",
                self.label()
            ),
            s => bail!("{}: {s} for {url}", self.label()),
        }
    }

    async fn json<T: DeserializeOwned>(&self, url: &Url) -> Result<Option<T>> {
        let Some(resp) = self.send(url).await? else {
            return Ok(None);
        };
        let v = resp
            .json()
            .await
            .with_context(|| format!("{}: reading {url}", self.label()))?;
        Ok(Some(v))
    }

    /// The v3 API base. Like ansible-galaxy: try the URL, then `URL/api/`;
    /// galaxy.ansible.com always uses `/api/`.
    async fn v3(&self) -> Result<&Url> {
        self.v3.get_or_try_init(|| self.discover()).await
    }

    async fn discover(&self) -> Result<Url> {
        let mut base = Url::parse(&with_slash(&self.server.url))
            .with_context(|| format!("{}: not a URL", self.label()))?;
        if base.host_str() == Some("galaxy.ansible.com") && base.path() == "/" {
            base = base.join("api/")?;
        }
        let mut tried = vec![base.clone()];
        let mut root = self.json::<Root>(&base).await.ok().flatten();
        if root.is_none() && !base.path().ends_with("/api/") {
            let api = base.join("api/")?;
            tried.push(api.clone());
            root = self.json::<Root>(&api).await?;
            base = api;
        }
        let Some(root) = root else {
            let tried: Vec<String> = tried.iter().map(Url::to_string).collect();
            bail!(
                "{}: no Galaxy API found (tried {})",
                self.label(),
                tried.join(", ")
            );
        };
        let Some(v3) = root.available_versions.get("v3") else {
            bail!("{}: the server has no v3 API", self.label());
        };
        Ok(base.join(&with_slash(v3))?)
    }

    fn collection_url(&self, v3: &Url, ns: &str, name: &str, rest: &str) -> Result<Url> {
        Ok(v3.join(&format!("collections/{ns}/{name}/versions/{rest}"))?)
    }

    /// Every published version of `ns.name`; `None` if the server does not
    /// have it.
    pub async fn versions(&self, ns: &str, name: &str) -> Result<Option<Vec<String>>> {
        let v3 = self.v3().await?;
        let mut url = self.collection_url(v3, ns, name, &format!("?limit={PAGE}"))?;
        let mut out = Vec::new();
        loop {
            let Some(page) = self.json::<Page>(&url).await? else {
                return Ok(None);
            };
            out.extend(page.data.into_iter().map(|i| i.version));
            match page.links.next {
                Some(next) if out.len() < 100_000 => url = url.join(&next)?,
                _ => break,
            }
        }
        Ok((!out.is_empty()).then_some(out))
    }

    /// One version's download URL and digest; `None` if not published.
    pub async fn version(
        &self,
        ns: &str,
        name: &str,
        version: &str,
    ) -> Result<Option<VersionInfo>> {
        let v3 = self.v3().await?;
        let url = self.collection_url(v3, ns, name, &format!("{version}/"))?;
        self.json(&url).await
    }

    /// Upload a collection tarball; returns the import task URL. Galaxy
    /// rejects a version that already exists.
    pub async fn upload(&self, file_name: &str, bytes: Vec<u8>) -> Result<Url> {
        let v3 = self.v3().await?;
        let url = v3.join("artifacts/collections/")?;
        let sha256 = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(file_name.to_owned())
            .mime_str("application/octet-stream")?;
        let form = reqwest::multipart::Form::new()
            .text("sha256", sha256)
            .part("file", part);
        let resp = self
            .authed(self.http.post(url.clone()).multipart(form))
            .await?
            .send()
            .await
            .with_context(|| format!("{}: POST {url}", self.label()))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let hint = match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    "; check the server's token in ansible.cfg and that it may \
                     publish to this namespace"
                }
                StatusCode::CONFLICT => "; that version is already published",
                _ => "",
            };
            bail!(
                "{}: upload of {file_name} failed: {status}{}{hint}",
                self.label(),
                error_detail(&body)
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default()
            );
        }
        let task: UploadResponse = resp
            .json()
            .await
            .with_context(|| format!("{}: upload response has no task", self.label()))?;
        let base = Url::parse(&with_slash(&self.server.url))?;
        Ok(base.join(&task.task)?)
    }

    /// Poll an import task until it finishes or `timeout` passes. A failed
    /// import is an error carrying the server's error messages.
    pub async fn wait_import(&self, task: &Url, timeout: Duration) -> Result<Vec<String>> {
        let start = Instant::now();
        let mut delay = Duration::from_secs(2);
        loop {
            let t: Task = self
                .json(task)
                .await?
                .with_context(|| format!("{}: import task {task} not found", self.label()))?;
            let state = t.state.to_lowercase();
            if t.finished_at.is_some() || matches!(state.as_str(), "completed" | "failed") {
                return finish(&self.label(), t);
            }
            if start.elapsed() + delay > timeout {
                bail!(
                    "{}: import still {} after {}s; follow it at {task}",
                    self.label(),
                    if state.is_empty() { "waiting" } else { &state },
                    timeout.as_secs()
                );
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 3 / 2).min(Duration::from_secs(30));
        }
    }

    /// Download a tarball (no digest check here; the caller verifies).
    pub async fn download(&self, url: &str) -> Result<Vec<u8>> {
        let v3 = self.v3().await?;
        let url = v3.join(url)?;
        let resp = self
            .send(&url)
            .await?
            .with_context(|| format!("{}: {url} not found", self.label()))?;
        Ok(resp
            .bytes()
            .await
            .with_context(|| format!("{}: downloading {url}", self.label()))?
            .to_vec())
    }
}

/// A finished task: its warnings, or an error if it failed.
fn finish(label: &str, t: Task) -> Result<Vec<String>> {
    let pick = |level: &str| -> Vec<String> {
        t.messages
            .iter()
            .filter(|m| m.level.eq_ignore_ascii_case(level))
            .map(|m| m.message.clone())
            .collect()
    };
    if t.state.eq_ignore_ascii_case("failed") {
        let mut lines = Vec::new();
        if let Some(e) = &t.error {
            let code = e.code.as_deref().unwrap_or("error");
            let what = e.description.as_deref().unwrap_or("import failed");
            lines.push(format!("{code}: {what}"));
        }
        lines.extend(pick("error"));
        if lines.is_empty() {
            lines.push("import failed with no message".into());
        }
        bail!("{label}: import failed:\n  {}", lines.join("\n  "));
    }
    Ok(pick("warning"))
}

/// The first useful message in a Galaxy error body (v3 `errors[]` or
/// `detail`), else the body itself, shortened.
fn error_detail(body: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(e) = v["errors"].as_array().and_then(|a| a.first()) {
            for k in ["detail", "title", "code"] {
                if let Some(s) = e[k].as_str() {
                    return Some(s.to_owned());
                }
            }
        }
        if let Some(s) = v["detail"].as_str() {
            return Some(s.to_owned());
        }
    }
    let trimmed = body.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(300).collect())
}

fn with_slash(s: &str) -> String {
    if s.ends_with('/') {
        s.to_owned()
    } else {
        format!("{s}/")
    }
}
