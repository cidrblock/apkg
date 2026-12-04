//! Registry credentials from Podman/Docker auth files.
//!
//! Lookup order follows Podman: `$REGISTRY_AUTH_FILE`,
//! `$XDG_RUNTIME_DIR/containers/auth.json`, `$XDG_CONFIG_HOME` (or
//! `~/.config`)`/containers/auth.json`, then `$DOCKER_CONFIG/config.json` or
//! `~/.docker/config.json`. Inline `auth`, `username`/`password`,
//! `identitytoken`, and Docker credential helpers (`credHelpers`,
//! `credsStore`) are supported.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use base64::Engine;
use oci_client::secrets::RegistryAuth;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct AuthFile {
    #[serde(default)]
    auths: BTreeMap<String, AuthEntry>,
    #[serde(default, rename = "credHelpers")]
    cred_helpers: BTreeMap<String, String>,
    #[serde(default, rename = "credsStore")]
    creds_store: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct AuthEntry {
    #[serde(default)]
    auth: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default, rename = "identitytoken")]
    identity_token: Option<String>,
}

/// Where credentials for a registry came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSource {
    File(PathBuf),
    Helper(String),
    Anonymous,
}

impl std::fmt::Display for AuthSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(p) => write!(f, "{}", p.display()),
            Self::Helper(h) => write!(f, "docker-credential-{h}"),
            Self::Anonymous => f.write_str("anonymous"),
        }
    }
}

/// Resolved credentials and their source.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub auth: RegistryAuth,
    pub source: AuthSource,
}

/// Candidate auth files in lookup order for the given environment.
pub fn candidates(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty());
    let home = get("HOME").map(PathBuf::from);
    let mut out = Vec::new();
    if let Some(p) = get("REGISTRY_AUTH_FILE") {
        out.push(PathBuf::from(p));
    }
    if let Some(dir) = get("XDG_RUNTIME_DIR") {
        out.push(Path::new(&dir).join("containers/auth.json"));
    }
    match get("XDG_CONFIG_HOME") {
        Some(dir) => out.push(Path::new(&dir).join("containers/auth.json")),
        None => out.extend(
            home.as_ref()
                .map(|h| h.join(".config/containers/auth.json")),
        ),
    }
    match get("DOCKER_CONFIG") {
        Some(dir) => out.push(Path::new(&dir).join("config.json")),
        None => out.extend(home.as_ref().map(|h| h.join(".docker/config.json"))),
    }
    out
}

/// Keys under which `host` may appear in an auth file.
fn host_keys(host: &str) -> Vec<String> {
    let mut keys = vec![
        host.to_owned(),
        format!("https://{host}"),
        format!("http://{host}"),
        format!("https://{host}/v1/"),
        format!("https://{host}/v2/"),
    ];
    if matches!(
        host,
        "docker.io" | "registry-1.docker.io" | "index.docker.io"
    ) {
        keys.push("https://index.docker.io/v1/".into());
        keys.push("docker.io".into());
    }
    keys
}

fn decode_entry(entry: &AuthEntry) -> Result<Option<RegistryAuth>> {
    if let Some(token) = entry.identity_token.as_deref().filter(|t| !t.is_empty()) {
        // Docker's convention: an identity token is sent as the password of
        // the literal user `<token>` during the token exchange.
        return Ok(Some(RegistryAuth::Basic("<token>".into(), token.into())));
    }
    if let (Some(u), Some(p)) = (&entry.username, &entry.password) {
        return Ok(Some(RegistryAuth::Basic(u.clone(), p.clone())));
    }
    let Some(encoded) = entry.auth.as_deref().filter(|a| !a.is_empty()) else {
        return Ok(None);
    };
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .context("auth entry is not valid base64")?;
    let text = String::from_utf8(raw).context("auth entry is not UTF-8")?;
    let (user, pass) = text
        .split_once(':')
        .context("auth entry is not 'user:password'")?;
    Ok(Some(RegistryAuth::Basic(user.into(), pass.into())))
}

/// Helper invocation: `(helper name, host) -> credentials`.
pub(crate) type HelperFn<'a> = &'a dyn Fn(&str, &str) -> Result<Option<RegistryAuth>>;

/// Resolve `host` within one parsed auth file.
pub(crate) fn lookup_in(
    file: &AuthFile,
    host: &str,
    helper: HelperFn<'_>,
) -> Result<Option<(RegistryAuth, Option<String>)>> {
    let keys = host_keys(host);
    for key in &keys {
        if let Some(name) = file.cred_helpers.get(key) {
            if let Some(auth) = helper(name, host)? {
                return Ok(Some((auth, Some(name.clone()))));
            }
        }
    }
    for key in &keys {
        if let Some(auth) = file.auths.get(key).map(decode_entry).transpose()?.flatten() {
            return Ok(Some((auth, None)));
        }
    }
    if let Some(store) = &file.creds_store {
        if let Some(auth) = helper(store, host)? {
            return Ok(Some((auth, Some(store.clone()))));
        }
    }
    Ok(None)
}

#[derive(Deserialize)]
struct HelperReply {
    #[serde(rename = "Username")]
    username: String,
    #[serde(rename = "Secret")]
    secret: String,
}

/// `docker-credential-<name> get`, host on stdin. A failing helper means
/// "no credentials", matching Docker's behaviour.
fn run_helper(name: &str, host: &str) -> Result<Option<RegistryAuth>> {
    let program = format!("docker-credential-{name}");
    let Ok(mut child) = Command::new(&program)
        .arg("get")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        tracing::warn!("credential helper {program} not found");
        return Ok(None);
    };
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(host.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Ok(None);
    }
    let reply: HelperReply =
        serde_json::from_slice(&out.stdout).with_context(|| format!("{program} reply"))?;
    Ok(Some(if reply.username == "<token>" {
        RegistryAuth::Bearer(reply.secret)
    } else {
        RegistryAuth::Basic(reply.username, reply.secret)
    }))
}

/// Resolve credentials for `host` from the process environment.
pub fn resolve(host: &str) -> Result<Credentials> {
    resolve_with(host, &|k| std::env::var(k).ok(), &run_helper)
}

/// Resolve credentials for `host` with injectable environment and helper.
pub(crate) fn resolve_with(
    host: &str,
    env: &dyn Fn(&str) -> Option<String>,
    helper: HelperFn<'_>,
) -> Result<Credentials> {
    for path in candidates(env) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let file: AuthFile = serde_json::from_str(&text)
            .with_context(|| format!("parsing auth file {}", path.display()))?;
        if let Some((auth, helper_name)) = lookup_in(&file, host, helper)
            .with_context(|| format!("reading credentials for {host} from {}", path.display()))?
        {
            let source = match helper_name {
                Some(h) => AuthSource::Helper(h),
                None => AuthSource::File(path),
            };
            return Ok(Credentials { auth, source });
        }
    }
    Ok(Credentials {
        auth: RegistryAuth::Anonymous,
        source: AuthSource::Anonymous,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }

    fn no_helper(_: &str, _: &str) -> Result<Option<RegistryAuth>> {
        Ok(None)
    }

    fn basic(c: &Credentials) -> (String, String) {
        match &c.auth {
            RegistryAuth::Basic(u, p) => (u.clone(), p.clone()),
            other => panic!("expected basic, got {other:?}"),
        }
    }

    #[test]
    fn candidate_order() {
        let env = |k: &str| match k {
            "HOME" => Some("/h".to_owned()),
            "XDG_RUNTIME_DIR" => Some("/run/user/1".to_owned()),
            _ => None,
        };
        assert_eq!(
            candidates(&env),
            vec![
                PathBuf::from("/run/user/1/containers/auth.json"),
                PathBuf::from("/h/.config/containers/auth.json"),
                PathBuf::from("/h/.docker/config.json"),
            ]
        );
        let env = |k: &str| match k {
            "REGISTRY_AUTH_FILE" => Some("/a.json".to_owned()),
            "DOCKER_CONFIG" => Some("/d".to_owned()),
            "XDG_CONFIG_HOME" => Some("/c".to_owned()),
            _ => None,
        };
        assert_eq!(
            candidates(&env),
            vec![
                PathBuf::from("/a.json"),
                PathBuf::from("/c/containers/auth.json"),
                PathBuf::from("/d/config.json"),
            ]
        );
    }

    #[test]
    fn podman_file_wins_over_docker() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap().to_owned();
        let podman = dir.path().join(".config/containers");
        let docker = dir.path().join(".docker");
        std::fs::create_dir_all(&podman).unwrap();
        std::fs::create_dir_all(&docker).unwrap();
        let entry = |u: &str| {
            format!(
                r#"{{"auths":{{"reg.example:5000":{{"auth":"{}"}}}}}}"#,
                b64(&format!("{u}:pw"))
            )
        };
        std::fs::write(docker.join("config.json"), entry("docker")).unwrap();
        let env = move |k: &str| (k == "HOME").then(|| home.clone());

        let c = resolve_with("reg.example:5000", &env, &no_helper).unwrap();
        assert_eq!(basic(&c).0, "docker");

        std::fs::write(podman.join("auth.json"), entry("podman")).unwrap();
        let c = resolve_with("reg.example:5000", &env, &no_helper).unwrap();
        assert_eq!(basic(&c), ("podman".into(), "pw".into()));
        assert!(matches!(c.source, AuthSource::File(_)));

        let c = resolve_with("other.example", &env, &no_helper).unwrap();
        assert!(matches!(c.auth, RegistryAuth::Anonymous));
    }

    #[test]
    fn url_keys_username_password_and_tokens() {
        let file: AuthFile = serde_json::from_str(&format!(
            r#"{{"auths":{{
                "https://a.example/v2/":{{"auth":"{}"}},
                "b.example":{{"username":"u","password":"p"}},
                "c.example":{{"identitytoken":"tok"}},
                "d.example":{{"auth":"!!"}}
            }}}}"#,
            b64("x:y:z")
        ))
        .unwrap();
        let get = |h: &str| lookup_in(&file, h, &no_helper);
        assert!(
            matches!(get("a.example").unwrap(), Some((RegistryAuth::Basic(u, p), None)) if u == "x" && p == "y:z")
        );
        assert!(
            matches!(get("b.example").unwrap(), Some((RegistryAuth::Basic(u, _), None)) if u == "u")
        );
        assert!(
            matches!(get("c.example").unwrap(), Some((RegistryAuth::Basic(u, p), None)) if u == "<token>" && p == "tok")
        );
        assert!(get("d.example").is_err());
        assert!(get("e.example").unwrap().is_none());
    }

    #[test]
    fn helpers_take_precedence() {
        let file: AuthFile = serde_json::from_str(&format!(
            r#"{{"auths":{{"a.example":{{"auth":"{}"}}}},
                 "credHelpers":{{"a.example":"ecr"}},
                 "credsStore":"desktop"}}"#,
            b64("file:pw")
        ))
        .unwrap();
        let helper = |name: &str, _host: &str| -> Result<Option<RegistryAuth>> {
            Ok(Some(RegistryAuth::Basic(name.into(), "s".into())))
        };
        let (auth, h) = lookup_in(&file, "a.example", &helper).unwrap().unwrap();
        assert!(matches!(auth, RegistryAuth::Basic(u, _) if u == "ecr"));
        assert_eq!(h.as_deref(), Some("ecr"));
        let (_, h) = lookup_in(&file, "z.example", &helper).unwrap().unwrap();
        assert_eq!(h.as_deref(), Some("desktop"));
        // Helper with no answer falls back to the inline entry.
        let (auth, h) = lookup_in(&file, "a.example", &no_helper).unwrap().unwrap();
        assert!(matches!(auth, RegistryAuth::Basic(u, _) if u == "file"));
        assert!(h.is_none());
    }
}
