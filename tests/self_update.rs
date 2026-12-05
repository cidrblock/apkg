//! `apkg self-update` end to end against a local fake of the GitHub API:
//! a copy of the real binary replaces itself with a downloaded "release".

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};

use sha2::{Digest, Sha256};

const TARGET: &str = env!("APKG_TARGET");

fn targz(path: &str, data: &[u8]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o755);
    h.set_cksum();
    b.append_data(&mut h, path, data).unwrap();
    b.into_inner().unwrap().finish().unwrap()
}

/// Serve the routes `make(base_url)` returns, in a background thread.
fn serve(make: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = make(&base);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                Some((_, b)) => ("200 OK", b.clone()),
                None => ("404 Not Found", b"{}".to_vec()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    base
}

/// A fake GitHub with release `version`, whose binary is a script that
/// prints `apkg <reports>`. `corrupt` publishes a wrong checksum.
fn fake_github(version: &str, reports: &str, corrupt: bool) -> String {
    let stem = format!("apkg-{version}-{TARGET}");
    let script = format!("#!/bin/sh\necho apkg {reports}\n");
    let tgz = targz(&format!("{stem}/apkg"), script.as_bytes());
    let sum = if corrupt {
        "0".repeat(64)
    } else {
        hex::encode(Sha256::digest(&tgz))
    };
    let version = version.to_owned();
    serve(move |base| {
        let archive = format!("/dl/{stem}.tar.gz");
        let checksum = format!("{archive}.sha256");
        let json = serde_json::json!({
            "tag_name": format!("v{version}"),
            "html_url": format!("{base}/release"),
            "assets": [
                {"name": format!("{stem}.tar.gz"),
                 "browser_download_url": format!("{base}{archive}")},
                {"name": format!("{stem}.tar.gz.sha256"),
                 "browser_download_url": format!("{base}{checksum}")},
            ]
        })
        .to_string()
        .into_bytes();
        vec![
            (
                "/repos/acme/apkg/releases?per_page=50".into(),
                format!(
                    "[{{\"tag_name\": \"v0.0.1\", \"draft\": false}}, {}]",
                    String::from_utf8_lossy(&json)
                )
                .into_bytes(),
            ),
            (format!("/repos/acme/apkg/releases/tags/v{version}"), json),
            (archive, tgz),
            (checksum, format!("{sum}  {stem}.tar.gz\n").into_bytes()),
        ]
    })
}

/// A private copy of the real binary, so replacing it is harmless.
fn copy_apkg(dir: &Path) -> std::path::PathBuf {
    let exe = dir.join("apkg");
    std::fs::copy(env!("CARGO_BIN_EXE_apkg"), &exe).unwrap();
    exe
}

fn run(exe: &Path, api: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(exe);
    cmd.arg("self-update")
        .args(args)
        .env("APKG_UPDATE_API", api)
        .env("APKG_UPDATE_REPO", "acme/apkg")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env("NO_COLOR", "1");
    output(&mut cmd)
}

/// Run `cmd`, retrying "text file busy": a freshly copied binary can still
/// be open for writing in a child another test thread forked meanwhile.
fn output(cmd: &mut Command) -> Output {
    for _ in 0..50 {
        match cmd.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other.unwrap(),
        }
    }
    panic!("{cmd:?}: executable stayed busy");
}

/// `cmd.spawn()` with the same "text file busy" retry as [`output`].
fn spawn(cmd: &mut Command) -> std::process::Child {
    for _ in 0..50 {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other.unwrap(),
        }
    }
    panic!("{cmd:?}: executable stayed busy");
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn version_of(exe: &Path) -> String {
    let o = output(Command::new(exe).arg("--version"));
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

#[test]
fn updates_itself() {
    let dir = tempfile::tempdir().unwrap();
    let exe = copy_apkg(dir.path());
    let current = format!("apkg {}", env!("CARGO_PKG_VERSION"));
    let api = fake_github("99.0.0", "99.0.0", false);

    let o = run(&exe, &api, &["--check", "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let report: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(report["outcome"], "available");
    assert_eq!(report["latest"], "99.0.0");
    assert_eq!(version_of(&exe), current, "--check changes nothing");

    let o = run(&exe, &api, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("→ 99.0.0"), "{}", text(&o));
    assert_eq!(version_of(&exe), "apkg 99.0.0");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no leftovers"
    );
}

#[test]
fn up_to_date_and_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let exe = copy_apkg(dir.path());
    let current = format!("apkg {}", env!("CARGO_PKG_VERSION"));

    let same = fake_github(env!("CARGO_PKG_VERSION"), "x", false);
    let o = run(&exe, &same, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("up to date"), "{}", text(&o));

    let bad_sum = fake_github("99.0.0", "99.0.0", true);
    let o = run(&exe, &bad_sum, &[]);
    assert!(!o.status.success());
    assert!(
        text(&o).contains("does not match its checksum"),
        "{}",
        text(&o)
    );
    assert_eq!(version_of(&exe), current);

    let liar = fake_github("99.0.0", "1.0.0", false);
    let o = run(&exe, &liar, &[]);
    assert!(!o.status.success());
    assert!(
        text(&o).contains("did not report version 99.0.0"),
        "{}",
        text(&o)
    );
    assert_eq!(version_of(&exe), current);

    let o = run(&exe, &liar, &["--version", "98.0.0"]);
    assert!(!o.status.success());
    assert!(text(&o).contains("release v98.0.0"), "{}", text(&o));
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no leftovers"
    );
}

/// Run `apkg <args>` as if on a terminal, answering `answer`.
fn interactive(exe: &Path, api: &str, cache: &Path, args: &[&str], answer: &str) -> Output {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env("APKG_UPDATE_API", api)
        .env("APKG_UPDATE_REPO", "acme/apkg")
        .env("APKG_UPDATE_ASSUME_TTY", "1")
        .env("APKG_CACHE_DIR", cache)
        .env_remove("CI")
        .env_remove("APKG_NO_UPDATE_CHECK")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = spawn(&mut cmd);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(answer.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

const ASKED: &str = "is available (you have";

#[test]
fn prompt_yes_updates_and_reruns() {
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let exe = copy_apkg(dir.path());
    let api = fake_github("99.0.0", "99.0.0", false);

    let o = interactive(
        &exe,
        &api,
        cache.path(),
        &["inspect", "missing.tar.gz"],
        "\n",
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("apkg 99.0.0 is available"),
        "{}",
        text(&o)
    );
    // The re-run command is the new binary (a script printing its version).
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "apkg 99.0.0");
    assert_eq!(version_of(&exe), "apkg 99.0.0");
}

#[test]
fn prompt_no_skips_and_snoozes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let exe = copy_apkg(dir.path());
    let current = format!("apkg {}", env!("CARGO_PKG_VERSION"));
    let api = fake_github("99.0.0", "99.0.0", false);
    let args = ["inspect", "missing.tar.gz"];

    let o = interactive(&exe, &api, cache.path(), &args, "n\n");
    assert!(text(&o).contains(ASKED), "{}", text(&o));
    assert!(text(&o).contains("Skipped"), "{}", text(&o));
    assert!(
        !o.status.success(),
        "the original command ran: {}",
        text(&o)
    );
    assert_eq!(version_of(&exe), current);

    let o = interactive(&exe, &api, cache.path(), &args, "");
    assert!(!text(&o).contains(ASKED), "declined today: {}", text(&o));

    // Never asked in CI or with --json.
    let fresh = tempfile::tempdir().unwrap();
    let mut ci = Command::new(&exe);
    ci.args(args)
        .env("APKG_UPDATE_API", &api)
        .env("APKG_UPDATE_REPO", "acme/apkg")
        .env("APKG_UPDATE_ASSUME_TTY", "1")
        .env("APKG_CACHE_DIR", fresh.path())
        .env("CI", "true");
    assert!(!text(&output(&mut ci)).contains(ASKED));
    let o = interactive(&exe, &api, fresh.path(), &["--json", "inspect", "x"], "y\n");
    assert!(!text(&o).contains(ASKED), "{}", text(&o));
    assert_eq!(version_of(&exe), current);
}
