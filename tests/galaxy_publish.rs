//! `apkg publish --server`: upload to a local fake of the Galaxy v3
//! API and follow the import task, configured through ansible.cfg.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};

use common::{apkg, ok, project, stderr, stdout};

const TOKEN: &str = "pub-t0ken";
const TASK: &str = "/api/v3/imports/collections/42/";

/// How the fake answers the upload and the task.
#[derive(Clone, Copy)]
enum Mode {
    /// 202, then "running" once, then "completed" with one warning.
    Accept,
    /// 202, then "failed" with an error.
    ImportFails,
    /// 409 with a v3 error body.
    Conflict,
}

/// Upload bodies the fake received.
type Seen = Arc<Mutex<Vec<Vec<u8>>>>;

fn serve(mode: Mode) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let uploads = seen.clone();
    std::thread::spawn(move || {
        let mut polls = 0;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let (mut authed, mut len) = (false, 0usize);
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
                let h = h.trim().to_lowercase();
                authed |= h == format!("authorization: token {}", TOKEN.to_lowercase());
                if let Some(v) = h.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; len];
            let _ = reader.read_exact(&mut body);
            let mut parts = line.split_whitespace();
            let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let (status, reply) = match (method, path) {
                _ if !authed => ("401 Unauthorized", "{}".to_owned()),
                ("GET", "/api/") => (
                    "200 OK",
                    r#"{"available_versions": {"v3": "v3/"}}"#.to_owned(),
                ),
                ("POST", "/api/v3/artifacts/collections/") => {
                    uploads.lock().unwrap().push(body);
                    match mode {
                        Mode::Conflict => (
                            "409 Conflict",
                            r#"{"errors": [{"status": "409", "code": "conflict.collection_exists", "detail": "Collection acme-demo-1.0.0 already exists."}]}"#.to_owned(),
                        ),
                        _ => ("202 Accepted", format!(r#"{{"task": "{TASK}"}}"#)),
                    }
                }
                ("GET", TASK) => {
                    polls += 1;
                    let body = match (mode, polls) {
                        (Mode::Accept, 1) => r#"{"state": "running", "finished_at": null}"#,
                        (Mode::Accept, _) => {
                            r#"{"state": "completed", "finished_at": "2026-12-04T00:00:00Z", "messages": [{"level": "INFO", "message": "imported"}, {"level": "WARNING", "message": "no changelog"}]}"#
                        }
                        _ => {
                            r#"{"state": "failed", "finished_at": "2026-12-04T00:00:00Z", "error": {"code": "GalaxyImportError", "description": "Invalid galaxy.yml"}, "messages": [{"level": "ERROR", "message": "license is required"}]}"#
                        }
                    };
                    ("200 OK", body.to_owned())
                }
                _ => ("404 Not Found", "{}".to_owned()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (base, seen)
}

fn cfg(dir: &Path, url: &str) -> std::path::PathBuf {
    let path = dir.join("ansible.cfg");
    std::fs::write(
        &path,
        format!(
            "[galaxy]\nserver_list = hub\n\n[galaxy_server.hub]\nurl = {url}/api/\ntoken = {TOKEN}\n"
        ),
    )
    .unwrap();
    path
}

fn publish(home: &Path, proj: &Path, cfg: &Path, args: &[&str]) -> Output {
    apkg(home)
        .env("ANSIBLE_CONFIG", cfg)
        .args(["publish", "--path"])
        .arg(proj)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn publish_to_galaxy_follows_the_import() {
    let (url, seen) = serve(Mode::Accept);
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let cfg = cfg(home.path(), &url);

    let out = ok(publish(
        home.path(),
        proj.path(),
        &cfg,
        &["--server", "hub"],
    ));
    let text = stdout(&out);
    assert!(text.contains("collection published"), "{text}");
    assert!(text.contains("galaxy:"), "{text}");
    assert!(text.contains("acme.demo 1.0.0"), "{text}");
    assert!(text.contains("no changelog"), "{text}");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let body = String::from_utf8_lossy(&seen[0]);
    assert!(body.contains("name=\"sha256\""), "{body}");
    assert!(
        body.contains("filename=\"acme-demo-1.0.0.tar.gz\""),
        "{body}"
    );
}

#[test]
fn galaxy_dry_run_contacts_nothing() {
    let (url, seen) = serve(Mode::Accept);
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");
    let cfg = cfg(home.path(), &url);
    let out = ok(publish(
        home.path(),
        proj.path(),
        &cfg,
        &["--server", "hub", "--dry-run"],
    ));
    let text = stdout(&out);
    assert!(text.contains("would publish"), "{text}");
    assert!(
        text.contains("upload acme-demo-1.0.0.tar.gz to galaxy server 'hub'"),
        "{text}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn galaxy_rejections_are_explained() {
    let home = tempfile::tempdir().unwrap();
    let proj = project("collection");

    let (url, _) = serve(Mode::ImportFails);
    let cfg_path = cfg(home.path(), &url);
    let out = publish(home.path(), proj.path(), &cfg_path, &["--server", "hub"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("import failed"), "{err}");
    assert!(
        err.contains("GalaxyImportError: Invalid galaxy.yml"),
        "{err}"
    );
    assert!(err.contains("license is required"), "{err}");

    let (url, _) = serve(Mode::Conflict);
    let cfg_path = cfg(home.path(), &url);
    let out = publish(home.path(), proj.path(), &cfg_path, &["--server", "hub"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("409"), "{err}");
    assert!(err.contains("already exists"), "{err}");

    let out = publish(home.path(), proj.path(), &cfg_path, &["--server", "nope"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no galaxy server named 'nope'"));
}
