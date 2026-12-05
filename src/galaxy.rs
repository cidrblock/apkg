//! Galaxy v3 API client (galaxy.ansible.com, Automation Hub, private
//! Galaxy NG / Pulp servers) and the `ansible.cfg` server settings.
//!
//! Installing lists a collection's versions, reads one version's download
//! URL and sha256, and downloads the tarball. Publishing uploads a tarball
//! to `artifacts/collections/` and follows the import task.

pub mod ansible_cfg;
mod auth;
mod client;
pub mod ini;

use std::time::Duration;

pub use auth::Auth;
pub use client::{Client, Import, VersionInfo};

/// One Galaxy server. `Debug` never shows secrets (see [`Auth`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    /// `[galaxy_server.NAME]` name, or `galaxy` for the default server.
    pub name: String,
    pub url: String,
    pub auth: Auth,
    pub validate_certs: bool,
    pub timeout: Duration,
}

impl Server {
    /// Host (and port) of the server URL, for labels.
    pub fn host(&self) -> String {
        reqwest::Url::parse(&self.url)
            .ok()
            .and_then(|u| {
                let host = u.host_str()?.to_owned();
                Some(match u.port() {
                    Some(p) => format!("{host}:{p}"),
                    None => host,
                })
            })
            .unwrap_or_else(|| self.url.clone())
    }
}

#[cfg(test)]
mod tests;
