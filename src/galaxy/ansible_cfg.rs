//! Galaxy servers as `ansible-galaxy` sees them: `[galaxy] server_list`,
//! `[galaxy_server.NAME]` sections, `ANSIBLE_GALAXY_*` overrides and the
//! token file. Environment beats `ansible.cfg` beats defaults. With no
//! server list: one server, `[galaxy] server` (default Galaxy), with the
//! token file's token.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::ini::Ini;
use super::{Auth, Server};

pub const DEFAULT_SERVER: &str = "https://galaxy.ansible.com";
const DEFAULT_TIMEOUT: u64 = 60;

/// Everything read from the system, so the logic is pure and testable.
#[derive(Debug, Default)]
pub struct Inputs {
    pub env: HashMap<String, String>,
    pub config: Option<(PathBuf, Ini)>,
    pub home: Option<PathBuf>,
}

impl Inputs {
    pub fn from_env(cwd: &Path) -> Result<Self> {
        let env: HashMap<String, String> = std::env::vars().collect();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let config = match find_config(&env, cwd, home.as_deref()) {
            Some(path) => {
                let text = std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                let ini =
                    Ini::parse(&text).with_context(|| format!("parsing {}", path.display()))?;
                Some((path, ini))
            }
            None => None,
        };
        Ok(Self { env, config, home })
    }

    /// `env` else `[section] key`; empty counts as unset.
    fn setting(&self, env: &str, section: &str, key: &str) -> Option<String> {
        self.env
            .get(env)
            .cloned()
            .or_else(|| {
                let (_, ini) = self.config.as_ref()?;
                ini.get(section, key).map(str::to_owned)
            })
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }

    fn server_setting(&self, name: &str, key: &str) -> Option<String> {
        let env = format!(
            "ANSIBLE_GALAXY_SERVER_{}_{}",
            name.to_uppercase(),
            key.to_uppercase()
        );
        self.setting(&env, &format!("galaxy_server.{name}"), key)
    }

    /// The token in the Galaxy token file (`token: ...`), if any.
    pub fn file_token(&self) -> Option<String> {
        let home = self.home.as_deref();
        let path = match self.setting("ANSIBLE_GALAXY_TOKEN_PATH", "galaxy", "token_path") {
            Some(p) => expand_home(&p, home),
            None => {
                let ansible_home = match self.setting("ANSIBLE_HOME", "defaults", "home") {
                    Some(h) => expand_home(&h, home),
                    None => home?.join(".ansible"),
                };
                ansible_home.join("galaxy_token")
            }
        };
        token_from_yaml(&std::fs::read_to_string(path).ok()?)
    }
}

/// `$ANSIBLE_CONFIG` (file, or directory holding one), `./ansible.cfg`,
/// `~/.ansible.cfg`, `/etc/ansible/ansible.cfg`: the first that exists.
pub fn find_config(
    env: &HashMap<String, String>,
    cwd: &Path,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(p) = env.get("ANSIBLE_CONFIG").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        candidates.push(if p.is_dir() { p.join("ansible.cfg") } else { p });
    }
    candidates.push(cwd.join("ansible.cfg"));
    if let Some(h) = home {
        candidates.push(h.join(".ansible.cfg"));
    }
    candidates.push(PathBuf::from("/etc/ansible/ansible.cfg"));
    candidates.into_iter().find(|p| p.is_file())
}

/// ansible-core's boolean words.
pub fn boolean(raw: &str) -> Option<bool> {
    match raw.trim().to_lowercase().as_str() {
        "y" | "yes" | "on" | "1" | "true" | "t" => Some(true),
        "n" | "no" | "off" | "0" | "false" | "f" | "" => Some(false),
        _ => None,
    }
}

pub fn token_from_yaml(text: &str) -> Option<String> {
    let doc: yaml_serde::Value = yaml_serde::from_str(text).ok()?;
    doc.get("token")?
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn expand_home(raw: &str, home: Option<&Path>) -> PathBuf {
    match (raw.strip_prefix("~/"), home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(raw),
    }
}

fn parse_bool(what: &str, v: &str) -> Result<bool> {
    boolean(v).with_context(|| format!("{what}: '{v}' is not a boolean"))
}

fn parse_secs(what: &str, v: &str) -> Result<u64> {
    v.parse()
        .with_context(|| format!("{what}: '{v}' is not a number of seconds"))
}

/// The Galaxy servers to use, in priority order.
pub fn servers(inputs: &Inputs) -> Result<Vec<Server>> {
    let validate = match inputs.setting("ANSIBLE_GALAXY_IGNORE", "galaxy", "ignore_certs") {
        Some(v) => !parse_bool("[galaxy] ignore_certs", &v)?,
        None => true,
    };
    let timeout = match inputs.setting("ANSIBLE_GALAXY_SERVER_TIMEOUT", "galaxy", "server_timeout")
    {
        Some(v) => parse_secs("[galaxy] server_timeout", &v)?,
        None => DEFAULT_TIMEOUT,
    };
    let list: Vec<String> = inputs
        .setting("ANSIBLE_GALAXY_SERVER_LIST", "galaxy", "server_list")
        .map(|l| {
            l.split([',', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if list.is_empty() {
        let url = inputs
            .setting("ANSIBLE_GALAXY_SERVER", "galaxy", "server")
            .unwrap_or_else(|| DEFAULT_SERVER.into());
        return Ok(vec![Server {
            name: "galaxy".into(),
            url,
            auth: inputs.file_token().map_or(Auth::None, Auth::Token),
            validate_certs: validate,
            timeout: Duration::from_secs(timeout),
        }]);
    }
    list.iter()
        .map(|name| server(inputs, name, validate, timeout))
        .collect()
}

/// The server to publish to: a name from `server_list` (or `galaxy` for
/// the default server), or a URL, which uses the token file like
/// `ansible-galaxy --server URL`.
pub fn select(inputs: &Inputs, name_or_url: &str) -> Result<Server> {
    let all = servers(inputs)?;
    if let Some(s) = all.iter().find(|s| s.name == name_or_url) {
        return Ok(s.clone());
    }
    if name_or_url.contains("://") {
        if let Some(s) = all
            .iter()
            .find(|s| s.url.trim_end_matches('/') == name_or_url.trim_end_matches('/'))
        {
            return Ok(s.clone());
        }
        let first = all.first();
        return Ok(Server {
            name: name_or_url.into(),
            url: name_or_url.into(),
            auth: inputs.file_token().map_or(Auth::None, Auth::Token),
            validate_certs: first.is_none_or(|s| s.validate_certs),
            timeout: first.map_or(Duration::from_secs(DEFAULT_TIMEOUT), |s| s.timeout),
        });
    }
    let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
    bail!(
        "no galaxy server named '{name_or_url}' (configured: {}); add it to \
         [galaxy] server_list in ansible.cfg, or pass a URL",
        names.join(", ")
    )
}

fn server(inputs: &Inputs, name: &str, validate: bool, timeout: u64) -> Result<Server> {
    let get = |k: &str| inputs.server_setting(name, k);
    let Some(url) = get("url") else {
        bail!(
            "galaxy server '{name}' is in server_list but has no url \
             (set url in [galaxy_server.{name}] or ANSIBLE_GALAXY_SERVER_{}_URL)",
            name.to_uppercase()
        );
    };
    let what = |k: &str| format!("[galaxy_server.{name}] {k}");
    let validate_certs = match get("validate_certs") {
        Some(v) => parse_bool(&what("validate_certs"), &v)?,
        None => validate,
    };
    let timeout = match get("timeout") {
        Some(v) => parse_secs(&what("timeout"), &v)?,
        None => timeout,
    };
    // ansible-galaxy's order: username, then auth_url, then token.
    let auth = if let Some(username) = get("username") {
        Auth::Basic {
            username,
            password: get("password"),
        }
    } else if let Some(auth_url) = get("auth_url") {
        Auth::Keycloak {
            auth_url,
            token: get("token"),
            client_id: get("client_id").unwrap_or_else(|| "cloud-services".into()),
            client_secret: get("client_secret"),
        }
    } else {
        get("token").map_or(Auth::None, Auth::Token)
    };
    Ok(Server {
        name: name.into(),
        url,
        auth,
        validate_certs,
        timeout: Duration::from_secs(timeout),
    })
}
