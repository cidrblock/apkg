//! Galaxy authentication, chosen the way ansible-galaxy chooses it.

use std::fmt;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::Deserialize;

#[derive(Clone, PartialEq)]
pub enum Auth {
    None,
    /// `Authorization: Token <token>` (Galaxy, Galaxy NG API tokens).
    Token(String),
    /// Exchange an offline/refresh token, or client credentials, at
    /// `auth_url` for a bearer token (Automation Hub via sso.redhat.com).
    Keycloak {
        auth_url: String,
        token: Option<String>,
        client_id: String,
        client_secret: Option<String>,
    },
    Basic {
        username: String,
        password: Option<String>,
    },
}

/// Never prints secret values.
impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Token(_) => f.write_str("Token(..)"),
            Self::Keycloak {
                auth_url,
                client_id,
                ..
            } => write!(f, "Keycloak({auth_url}, client_id {client_id})"),
            Self::Basic { username, .. } => write!(f, "Basic({username})"),
        }
    }
}

/// A bearer token from `auth_url` and when to refresh it.
pub struct Bearer {
    pub header: String,
    pub refresh_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    token_type: Option<String>,
}

impl Auth {
    /// The `Authorization` value for static kinds; `None` for no auth and
    /// for Keycloak (see [`fetch_bearer`]).
    pub fn static_header(&self) -> Option<String> {
        match self {
            Self::Token(t) => Some(format!("Token {t}")),
            Self::Basic { username, password } => {
                let raw = format!("{username}:{}", password.as_deref().unwrap_or_default());
                let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
                Some(format!("Basic {b64}"))
            }
            Self::None | Self::Keycloak { .. } => None,
        }
    }
}

/// Exchange the Keycloak credentials for a bearer token, refreshed at 2/3
/// of its lifetime (as ansible-galaxy does).
pub async fn fetch_bearer(http: &reqwest::Client, auth: &Auth) -> Result<Bearer> {
    let Auth::Keycloak {
        auth_url,
        token,
        client_id,
        client_secret,
    } = auth
    else {
        bail!("not a Keycloak server");
    };
    let mut form = vec![("client_id", client_id.as_str())];
    match (client_secret, token) {
        (Some(secret), _) => form.extend([
            ("client_secret", secret.as_str()),
            ("scope", "api.console"),
            ("grant_type", "client_credentials"),
        ]),
        (None, Some(t)) => {
            form.extend([
                ("refresh_token", t.as_str()),
                ("grant_type", "refresh_token"),
            ]);
        }
        (None, None) => bail!("auth_url is set but there is no token or client_secret"),
    }
    let resp = http
        .post(auth_url)
        .form(&form)
        .send()
        .await
        .with_context(|| format!("contacting {auth_url}"))?;
    if !resp.status().is_success() {
        bail!(
            "getting an access token from {auth_url} failed ({}); check the token",
            resp.status()
        );
    }
    let tr: TokenResponse = resp.json().await.context("reading the token response")?;
    let kind = tr.token_type.unwrap_or_else(|| "Bearer".into());
    Ok(Bearer {
        header: format!("{kind} {}", tr.access_token),
        refresh_at: Instant::now() + Duration::from_secs(tr.expires_in / 3 * 2),
    })
}
