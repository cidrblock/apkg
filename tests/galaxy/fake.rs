//! A fake Galaxy v3 server for the tests. Every request must carry
//! `Authorization: Token TOKEN`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

pub const TOKEN: &str = "s3kr1t";

/// Build a fixture collection's tarball with the fake ansible-galaxy.
pub fn tarball(fixture: &str, file: &str, out: &Path) -> PathBuf {
    let proj = super::common::project(fixture);
    let status = Command::new(super::common::fixtures().join("bin/ansible-galaxy"))
        .args(["collection", "build"])
        .arg(proj.path())
        .args(["--force", "--output-path"])
        .arg(out)
        .status()
        .unwrap();
    assert!(status.success());
    out.join(file)
}

fn serve(routes: Vec<(String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let want = format!("authorization: token {TOKEN}");
            let mut authed = false;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
                authed |= h.trim().to_lowercase() == want;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                _ if !authed => ("401 Unauthorized", b"{}".to_vec()),
                Some((_, b)) => ("200 OK", b.clone()),
                None => ("404 Not Found", b"{}".to_vec()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    base
}

/// Publish each `(fqcn, tarball)` as version 1.0.0, plus a listed 0.9.0
/// that serves the same tarball. `corrupt` publishes wrong digests.
pub fn galaxy(collections: &[(&str, &Path)], corrupt: bool) -> String {
    let mut routes = vec![(
        "/api/".to_owned(),
        br#"{"available_versions": {"v3": "v3/"}}"#.to_vec(),
    )];
    for (fqcn, path) in collections {
        let (ns, name) = fqcn.split_once('.').unwrap();
        let bytes = std::fs::read(path).unwrap();
        let sha = if corrupt {
            "0".repeat(64)
        } else {
            hex::encode(Sha256::digest(&bytes))
        };
        let base = format!("/api/v3/collections/{ns}/{name}/versions/");
        let list =
            r#"{"data": [{"version": "1.0.0"}, {"version": "0.9.0"}], "links": {"next": null}}"#;
        routes.push((format!("{base}?limit=100"), list.as_bytes().to_vec()));
        for v in ["1.0.0", "0.9.0"] {
            let file = format!("{ns}-{name}-{v}.tar.gz");
            let info = format!(
                r#"{{"version": "{v}", "download_url": "/download/{file}",
                   "artifact": {{"sha256": "{sha}", "filename": "{file}"}}}}"#
            );
            routes.push((format!("{base}{v}/"), info.into_bytes()));
            routes.push((format!("/download/{file}"), bytes.clone()));
        }
    }
    serve(routes)
}

pub fn ansible_cfg(dir: &Path, url: &str) -> PathBuf {
    let cfg = dir.join("ansible.cfg");
    let text = format!(
        "[galaxy]\nserver_list = fake\n\n[galaxy_server.fake]\nurl = {url}/\ntoken = {TOKEN}\n"
    );
    std::fs::write(&cfg, text).unwrap();
    cfg
}
