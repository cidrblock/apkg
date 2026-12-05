use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use super::ansible_cfg::{self, Inputs};
use super::ini::Ini;
use super::{Auth, Server};

#[test]
fn select_publish_server() {
    let i = inputs(
        "[galaxy]\nserver_list = hub, galaxy\n[galaxy_server.hub]\nurl = https://hub/\ntoken = t\n\
         [galaxy_server.galaxy]\nurl = https://galaxy.ansible.com/\n",
        &[],
        None,
    );
    let s = ansible_cfg::select(&i, "hub").unwrap();
    assert_eq!(
        (s.name.as_str(), s.auth.clone()),
        ("hub", Auth::Token("t".into()))
    );
    let s = ansible_cfg::select(&i, "https://hub").unwrap();
    assert_eq!(s.name, "hub");
    let s = ansible_cfg::select(&i, "https://other.example/api/").unwrap();
    assert_eq!(s.url, "https://other.example/api/");
    assert_eq!(s.auth, Auth::None);
    let e = ansible_cfg::select(&i, "nope").unwrap_err().to_string();
    assert!(e.contains("configured: hub, galaxy"), "{e}");

    // No server list: the default server is `galaxy`.
    let s = ansible_cfg::select(&inputs("", &[], None), "galaxy").unwrap();
    assert_eq!(s.url, ansible_cfg::DEFAULT_SERVER);
}

#[test]
fn ini_syntax() {
    let ini = Ini::parse(
        "# comment\n; other\n[galaxy]\nServer_List = a,\n  b\nserver: https://x\n\n[galaxy_server.a]\nurl=https://a/\nempty\n",
    )
    .unwrap();
    assert_eq!(ini.get("galaxy", "server_list"), Some("a,\nb"));
    assert_eq!(ini.get("galaxy", "SERVER"), Some("https://x"));
    assert_eq!(ini.get("galaxy_server.a", "url"), Some("https://a/"));
    assert_eq!(ini.get("galaxy_server.a", "empty"), Some(""));
    assert_eq!(ini.get("nope", "url"), None);
    assert!(Ini::parse("key = v\n").is_err());
    assert!(Ini::parse("[open\n").is_err());
}

fn inputs(cfg: &str, env: &[(&str, &str)], home: Option<PathBuf>) -> Inputs {
    Inputs {
        env: env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<HashMap<_, _>>(),
        config: Some((PathBuf::from("ansible.cfg"), Ini::parse(cfg).unwrap())),
        home,
    }
}

#[test]
fn default_server_uses_token_file() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".ansible")).unwrap();
    std::fs::write(home.path().join(".ansible/galaxy_token"), "token: abc\n").unwrap();
    let s = ansible_cfg::servers(&inputs("", &[], Some(home.path().into()))).unwrap();
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].url, ansible_cfg::DEFAULT_SERVER);
    assert_eq!(s[0].auth, Auth::Token("abc".into()));
    assert!(s[0].validate_certs);
    assert_eq!(s[0].timeout, Duration::from_secs(60));

    let s = ansible_cfg::servers(&inputs(
        "[galaxy]\nserver = https://hub.internal\nignore_certs = yes\n",
        &[],
        None,
    ))
    .unwrap();
    assert_eq!(s[0].url, "https://hub.internal");
    assert_eq!(s[0].auth, Auth::None);
    assert!(!s[0].validate_certs);
}

#[test]
fn server_list_in_order_with_auth_kinds() {
    let cfg = "[galaxy]\nserver_list = hub, galaxy, private\nserver_timeout = 5\n\
        [galaxy_server.hub]\nurl = https://console.redhat.com/api/automation-hub/content/published/\n\
        auth_url = https://sso/token\ntoken = OFFLINE\n\
        [galaxy_server.galaxy]\nurl = https://galaxy.ansible.com/\n\
        [galaxy_server.private]\nurl = https://p/\nusername = me\npassword = pw\nvalidate_certs = false\ntimeout = 9\n";
    let s = ansible_cfg::servers(&inputs(
        cfg,
        &[("ANSIBLE_GALAXY_SERVER_GALAXY_TOKEN", "envtok")],
        None,
    ))
    .unwrap();
    let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["hub", "galaxy", "private"]);
    assert!(
        matches!(&s[0].auth, Auth::Keycloak { client_id, .. } if client_id == "cloud-services")
    );
    assert_eq!(s[1].auth, Auth::Token("envtok".into()));
    assert_eq!(s[1].timeout, Duration::from_secs(5));
    assert!(matches!(&s[2].auth, Auth::Basic { username, .. } if username == "me"));
    assert!(!s[2].validate_certs);
    assert_eq!(s[2].timeout, Duration::from_secs(9));
    assert_eq!(s[0].host(), "console.redhat.com");

    // Debug output never carries secrets.
    let dbg = format!("{s:?}");
    assert!(!dbg.contains("OFFLINE") && !dbg.contains("envtok") && !dbg.contains("pw"));

    // The environment list wins; a listed server needs a url.
    let err = ansible_cfg::servers(&inputs(
        cfg,
        &[("ANSIBLE_GALAXY_SERVER_LIST", "nope")],
        None,
    ))
    .unwrap_err()
    .to_string();
    assert!(err.contains("'nope'") && err.contains("no url"), "{err}");
}

#[test]
fn token_file_and_booleans() {
    assert_eq!(ansible_cfg::token_from_yaml("token: x\n"), Some("x".into()));
    assert_eq!(ansible_cfg::token_from_yaml("token:\n"), None);
    assert_eq!(ansible_cfg::token_from_yaml("[]"), None);
    assert_eq!(ansible_cfg::boolean("On"), Some(true));
    assert_eq!(ansible_cfg::boolean("no"), Some(false));
    assert_eq!(ansible_cfg::boolean("maybe"), None);
}

#[test]
fn find_config_order() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".ansible.cfg"), "").unwrap();
    let env = HashMap::new();
    assert_eq!(
        ansible_cfg::find_config(&env, &cwd, Some(&home)),
        Some(home.join(".ansible.cfg"))
    );
    std::fs::write(cwd.join("ansible.cfg"), "").unwrap();
    assert_eq!(
        ansible_cfg::find_config(&env, &cwd, Some(&home)),
        Some(cwd.join("ansible.cfg"))
    );
    let env = HashMap::from([("ANSIBLE_CONFIG".to_owned(), home.display().to_string())]);
    std::fs::write(home.join("ansible.cfg"), "").unwrap();
    assert_eq!(
        ansible_cfg::find_config(&env, &cwd, Some(&home)),
        Some(home.join("ansible.cfg"))
    );
}

pub(crate) fn server(url: &str, auth: Auth) -> Server {
    Server {
        name: "test".into(),
        url: url.into(),
        auth,
        validate_certs: true,
        timeout: Duration::from_secs(5),
    }
}

/// Against the real galaxy.ansible.com: `cargo test -- --ignored live_galaxy`.
#[tokio::test]
#[ignore = "network"]
async fn live_galaxy() {
    let c = super::Client::new(server(ansible_cfg::DEFAULT_SERVER, Auth::None)).unwrap();
    let versions = c.versions("ansible", "utils").await.unwrap().unwrap();
    assert!(versions.iter().any(|v| v == "6.0.0"), "{versions:?}");
    assert!(versions.len() > 50);
    assert!(c.versions("nope_xx", "nope_yy").await.unwrap().is_none());
    let info = c
        .version("ansible", "utils", "6.0.0")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        info.artifact.sha256,
        "2ce5d0f18640b55bc2b6384334c26a099757df2e4cc7365dbbd5de25bc6c457d"
    );
    let bytes = c.download(&info.download_url).await.unwrap();
    crate::install::cache::verify(&format!("sha256:{}", info.artifact.sha256), &bytes).unwrap();
    assert!(
        c.version("ansible", "utils", "99.0.0")
            .await
            .unwrap()
            .is_none()
    );
}

/// Automation Hub style: the offline token is exchanged at auth_url.
#[tokio::test]
async fn keycloak_exchange() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    let seen = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).unwrap();
        let body = br#"{"access_token": "BEARER1", "expires_in": 900}"#;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    });
    let auth = Auth::Keycloak {
        auth_url: url,
        token: Some("OFFLINE".into()),
        client_id: "cloud-services".into(),
        client_secret: None,
    };
    crate::oci::install_crypto_provider();
    let http = reqwest::Client::new();
    let b = super::auth::fetch_bearer(&http, &auth).await.unwrap();
    assert_eq!(b.header, "Bearer BEARER1");
    let req = seen.join().unwrap();
    assert!(req.starts_with("POST /token"), "{req}");
    assert!(
        req.contains("grant_type=refresh_token") && req.contains("refresh_token=OFFLINE"),
        "{req}"
    );
    assert_eq!(Auth::Token("t".into()).static_header().unwrap(), "Token t");
    assert_eq!(
        Auth::Basic {
            username: "u".into(),
            password: Some("p".into())
        }
        .static_header()
        .unwrap(),
        "Basic dTpw"
    );
}
