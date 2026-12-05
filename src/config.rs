//! `apkg.toml` loading, environment overrides and registry path conventions.
//!
//! Every knob the design document lists as an "open configuration item"
//! (media types, registry path layout, catalog attachment) lives here with the
//! design-document value as its default, so a portal-specific deployment only
//! needs an `apkg.toml`, never a rebuild.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Name of the optional per-project configuration file.
pub const CONFIG_FILE: &str = "apkg.toml";

/// Default toolchain image, pinned to the matching `apkg` release.
pub const DEFAULT_TOOLCHAIN_IMAGE: &str = concat!(
    "ghcr.io/cidrblock/apkg-toolchain:",
    env!("CARGO_PKG_VERSION")
);

pub const ENV_TOOLCHAIN_IMAGE: &str = "APKG_TOOLCHAIN_IMAGE";
pub const ENV_REGISTRY: &str = "APKG_REGISTRY";
pub const ENV_RUNTIME: &str = "APKG_RUNTIME";

/// Where the toolchain (`ansible-builder`, `ansible-galaxy`) runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeMode {
    /// Host PATH if the tools are present, otherwise the toolchain container.
    #[default]
    Auto,
    /// Always the pinned toolchain container via `podman run`.
    Container,
    /// Always the host PATH.
    Host,
}

/// How the EE content catalog is attached when publishing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum CatalogMode {
    /// OCI referrer artifact and summary annotations on the image manifest.
    #[default]
    Both,
    /// Only an OCI referrer artifact whose `subject` is the EE manifest.
    Referrer,
    /// Only summary annotations on the EE image manifest.
    Annotations,
    /// Do not attach the catalog.
    None,
}

impl CatalogMode {
    pub fn annotations(self) -> bool {
        matches!(self, Self::Both | Self::Annotations)
    }
    pub fn referrer(self) -> bool {
        matches!(self, Self::Both | Self::Referrer)
    }
}

/// Parsed `apkg.toml`. All sections are optional.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub project: ProjectConfig,
    pub registry: RegistryConfig,
    pub toolchain: ToolchainConfig,
    pub ee: EeConfig,
    pub collection: CollectionConfig,
    /// Extra annotations added to every pushed manifest.
    pub annotations: BTreeMap<String, String>,
    /// Where `apkg install` looks collections up, in order (`[[source]]`).
    /// Empty: the configured registry, then the `ansible.cfg` Galaxy
    /// servers.
    #[serde(rename = "source")]
    pub sources: Vec<SourceConfig>,
}

/// `[project]`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectConfig {
    /// Content type id (`ee`, `collection`); needed only when the directory
    /// holds manifests for more than one type. Default: detected.
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// One `[[source]]` entry.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    #[serde(rename = "type")]
    pub kind: SourceKind,
    /// Label in output and for `--server`; defaults to the URL's host.
    pub name: Option<String>,
    /// Registry `host[/prefix]` or Galaxy server URL. Not for `ansible-cfg`.
    pub url: Option<String>,
    /// Only these namespaces come from this source, and only from it.
    #[serde(default)]
    pub namespaces: Vec<String>,
    /// Registry: plain HTTP. Galaxy: skip TLS verification.
    #[serde(default)]
    pub insecure: bool,
    /// Galaxy: environment variable holding an API token.
    pub token_env: Option<String>,
    /// Galaxy: token exchange URL (Automation Hub's sso.redhat.com);
    /// the token from `token_env` is the offline token.
    pub auth_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    Registry,
    Galaxy,
    /// Every Galaxy server `ansible-galaxy` would use (`ansible.cfg`).
    AnsibleCfg,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct RegistryConfig {
    /// Registry host, optionally with a path prefix (`registry.internal/platform`).
    pub url: Option<String>,
    /// Use plain HTTP and skip TLS verification.
    pub insecure: bool,
    /// Repository template for EEs. Placeholders: `{name}`.
    pub ee_path: String,
    /// Repository template for collections. Placeholders: `{namespace}`, `{name}`.
    pub collection_path: String,
}

impl Default for RegistryConfig {
    fn default() -> Self {
        Self {
            url: None,
            insecure: false,
            ee_path: "ee/{name}".into(),
            collection_path: "collections/{namespace}/{name}".into(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ToolchainConfig {
    pub image: Option<String>,
    pub runtime: Option<RuntimeMode>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct EeConfig {
    /// Image name; defaults to the project directory name.
    pub name: Option<String>,
    /// Image tag; defaults to `latest`.
    pub version: Option<String>,
    pub description: Option<String>,
    pub maintainers: Vec<String>,
    /// How the content catalog is attached on publish.
    pub catalog: CatalogMode,
    /// Prefix for summary annotation keys.
    pub annotation_prefix: String,
    /// Upper bound, in bytes, for the collection-list annotation value.
    pub max_collections_annotation: usize,
    /// Artifact type (and layer media type) of the catalog referrer.
    pub catalog_artifact_type: String,
    /// Target platforms (`os/arch[/variant]`). Empty builds for the host
    /// only; one or more builds each and publishes an image index.
    pub platforms: Vec<String>,
}

impl Default for EeConfig {
    fn default() -> Self {
        Self {
            name: None,
            version: None,
            description: None,
            maintainers: Vec::new(),
            catalog: CatalogMode::Both,
            annotation_prefix: "io.ansible.ee".into(),
            max_collections_annotation: 8192,
            catalog_artifact_type: "application/vnd.ansible.ee.catalog.v1+json".into(),
            platforms: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct CollectionConfig {
    pub artifact_type: String,
    pub config_media_type: String,
    pub layer_media_type: String,
    /// Also push the collection README as a second layer.
    pub include_readme: bool,
    pub readme_media_type: String,
    /// Prefix for portal-specific annotation keys.
    pub annotation_prefix: String,
}

impl Default for CollectionConfig {
    fn default() -> Self {
        Self {
            artifact_type: "application/vnd.ansible.collection".into(),
            config_media_type: "application/vnd.ansible.collection.manifest.v1+json".into(),
            layer_media_type: "application/vnd.ansible.collection.tar+gzip".into(),
            include_readme: true,
            readme_media_type: "text/markdown".into(),
            annotation_prefix: "io.ansible.collection".into(),
        }
    }
}

impl Config {
    /// Load `apkg.toml` from `dir`, or defaults if it does not exist.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(CONFIG_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }

    /// Toolchain image: CLI flag > env > `apkg.toml` > pinned default.
    pub fn toolchain_image(&self, flag: Option<&str>, env: Option<String>) -> String {
        flag.map(str::to_owned)
            .or(env.filter(|v| !v.is_empty()))
            .or_else(|| self.toolchain.image.clone())
            .unwrap_or_else(|| DEFAULT_TOOLCHAIN_IMAGE.to_owned())
    }

    /// Runtime mode: CLI flag > env > `apkg.toml` > auto.
    pub fn runtime(&self, flag: Option<RuntimeMode>, env: Option<String>) -> Result<RuntimeMode> {
        if let Some(mode) = flag {
            return Ok(mode);
        }
        if let Some(value) = env.filter(|v| !v.is_empty()) {
            return <RuntimeMode as clap::ValueEnum>::from_str(&value, true)
                .map_err(|_| anyhow::anyhow!("invalid {ENV_RUNTIME} value '{value}'"));
        }
        Ok(self.toolchain.runtime.unwrap_or_default())
    }

    /// Registry: CLI flag > env > `apkg.toml`. `insecure_flag` forces HTTP.
    pub fn registry(
        &self,
        flag: Option<&str>,
        env: Option<String>,
        insecure_flag: bool,
    ) -> Result<Registry> {
        let raw = flag
            .map(str::to_owned)
            .or(env.filter(|v| !v.is_empty()))
            .or_else(|| self.registry.url.clone())
            .context(
                "no registry configured: pass --registry, set APKG_REGISTRY, \
                 or set [registry] url in apkg.toml",
            )?;
        Registry::parse(&raw, self.registry.insecure || insecure_flag)
    }
}

/// A registry host plus optional repository prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    pub host: String,
    pub prefix: Option<String>,
    pub insecure: bool,
}

impl Registry {
    /// Parse `host[:port][/prefix]`, optionally with an `http://` or
    /// `https://` scheme. `http://` implies `insecure`.
    pub fn parse(raw: &str, insecure: bool) -> Result<Self> {
        let trimmed = raw.trim().trim_end_matches('/');
        let (rest, insecure) = if let Some(rest) = trimmed.strip_prefix("http://") {
            (rest, true)
        } else if let Some(rest) = trimmed.strip_prefix("https://") {
            (rest, insecure)
        } else {
            (trimmed, insecure)
        };
        let (host, prefix) = match rest.split_once('/') {
            Some((h, p)) => (h, Some(p.trim_matches('/').to_owned())),
            None => (rest, None),
        };
        if host.is_empty() || host.contains(char::is_whitespace) {
            bail!("invalid registry '{raw}'");
        }
        Ok(Self {
            host: host.to_owned(),
            prefix: prefix.filter(|p| !p.is_empty()),
            insecure,
        })
    }

    /// Repository path including the registry prefix.
    pub fn repository(&self, repo: &str) -> String {
        match &self.prefix {
            Some(p) => format!("{p}/{repo}"),
            None => repo.to_owned(),
        }
    }

    /// `host/prefix/repo:tag`.
    pub fn reference(&self, repo: &str, tag: &str) -> String {
        format!("{}/{}:{}", self.host, self.repository(repo), tag)
    }
}

/// Expand `{key}` placeholders in a repository template. Values are
/// lower-cased because OCI repository names must be lowercase.
pub fn expand(template: &str, vars: &[(&str, &str)]) -> Result<String> {
    let mut out = template.to_owned();
    for (key, value) in vars {
        out = out.replace(&format!("{{{key}}}"), &value.to_lowercase());
    }
    if out.contains('{') || out.contains('}') {
        bail!("unknown placeholder in repository template '{template}'");
    }
    Ok(out.trim_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_document() {
        let c = Config::default();
        assert_eq!(c.registry.ee_path, "ee/{name}");
        assert_eq!(c.registry.collection_path, "collections/{namespace}/{name}");
        assert_eq!(
            c.collection.artifact_type,
            "application/vnd.ansible.collection"
        );
        assert_eq!(
            c.collection.config_media_type,
            "application/vnd.ansible.collection.manifest.v1+json"
        );
        assert_eq!(
            c.collection.layer_media_type,
            "application/vnd.ansible.collection.tar+gzip"
        );
        assert_eq!(c.ee.catalog, CatalogMode::Both);
    }

    #[test]
    fn parses_full_file() {
        let c = Config::parse(
            r#"
            [registry]
            url = "registry.internal/platform"
            ee_path = "execution-environments/{name}"
            [toolchain]
            runtime = "container"
            [ee]
            name = "network-ee"
            catalog = "referrer"
            maintainers = ["a@example.com"]
            [collection]
            include_readme = false
            [annotations]
            "com.example.team" = "platform"
            "#,
        )
        .unwrap();
        assert_eq!(
            c.registry.url.as_deref(),
            Some("registry.internal/platform")
        );
        assert_eq!(c.toolchain.runtime, Some(RuntimeMode::Container));
        assert_eq!(c.ee.catalog, CatalogMode::Referrer);
        assert!(!c.collection.include_readme);
        assert_eq!(c.annotations["com.example.team"], "platform");
        // untouched defaults survive partial sections
        assert_eq!(c.registry.collection_path, "collections/{namespace}/{name}");
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(Config::parse("[registry]\nurll = \"x\"").is_err());
    }

    #[test]
    fn precedence_flag_env_file_default() {
        let mut c = Config::default();
        assert_eq!(c.toolchain_image(None, None), DEFAULT_TOOLCHAIN_IMAGE);
        c.toolchain.image = Some("file".into());
        assert_eq!(c.toolchain_image(None, None), "file");
        assert_eq!(c.toolchain_image(None, Some("env".into())), "env");
        assert_eq!(c.toolchain_image(None, Some(String::new())), "file");
        assert_eq!(c.toolchain_image(Some("flag"), Some("env".into())), "flag");

        assert_eq!(c.runtime(None, None).unwrap(), RuntimeMode::Auto);
        assert_eq!(
            c.runtime(None, Some("HOST".into())).unwrap(),
            RuntimeMode::Host
        );
        assert!(c.runtime(None, Some("bogus".into())).is_err());
        assert_eq!(
            c.runtime(Some(RuntimeMode::Container), Some("host".into()))
                .unwrap(),
            RuntimeMode::Container
        );
    }

    #[test]
    fn registry_parsing() {
        let r = Registry::parse("https://registry.internal/platform/", false).unwrap();
        assert_eq!(r.host, "registry.internal");
        assert_eq!(r.prefix.as_deref(), Some("platform"));
        assert!(!r.insecure);
        assert_eq!(
            r.reference("ee/x", "1.0"),
            "registry.internal/platform/ee/x:1.0"
        );

        let r = Registry::parse("http://localhost:5000", false).unwrap();
        assert!(r.insecure);
        assert_eq!(r.reference("ee/x", "1"), "localhost:5000/ee/x:1");
        assert!(Registry::parse("", false).is_err());
    }

    #[test]
    fn registry_missing_is_actionable() {
        let err = Config::default().registry(None, None, false).unwrap_err();
        assert!(err.to_string().contains("--registry"));
        let r = Config::default()
            .registry(None, Some("localhost:5000".into()), true)
            .unwrap();
        assert!(r.insecure);
    }

    #[test]
    fn template_expansion() {
        assert_eq!(
            expand(
                "collections/{namespace}/{name}",
                &[("namespace", "Acme"), ("name", "net")]
            )
            .unwrap(),
            "collections/acme/net"
        );
        assert!(expand("x/{bogus}", &[("name", "n")]).is_err());
    }
}
