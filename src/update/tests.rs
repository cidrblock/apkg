use semver::Version;

use super::*;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn release(tag: &str, names: &[&str]) -> Release {
    Release {
        tag_name: tag.into(),
        draft: false,
        html_url: String::new(),
        assets: names
            .iter()
            .map(|n| Asset {
                name: (*n).into(),
                browser_download_url: format!("https://dl.invalid/{n}"),
            })
            .collect(),
    }
}

/// A gzipped tar holding `files` (path, contents, mode).
pub(crate) fn targz(files: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (path, data, mode) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(*mode);
        h.set_cksum();
        b.append_data(&mut h, path, *data).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

#[test]
fn plans() {
    let auto = Request::default();
    assert_eq!(plan(&v("0.6.0"), &v("0.6.0"), &auto), Outcome::UpToDate);
    assert_eq!(plan(&v("0.6.0"), &v("0.7.0"), &auto), Outcome::Updated);
    // "latest" older than what runs (a dev build): leave it alone.
    assert_eq!(plan(&v("0.7.0"), &v("0.6.0"), &auto), Outcome::UpToDate);

    let check = Request {
        check: true,
        ..Request::default()
    };
    assert_eq!(plan(&v("0.6.0"), &v("0.7.0"), &check), Outcome::Available);
    assert_eq!(plan(&v("0.6.0"), &v("0.6.0"), &check), Outcome::UpToDate);

    let pinned = Request {
        version: Some(v("0.5.0")),
        ..Request::default()
    };
    assert_eq!(
        plan(&v("0.6.0"), &v("0.5.0"), &pinned),
        Outcome::Updated,
        "downgrade"
    );
    assert_eq!(plan(&v("0.5.0"), &v("0.5.0"), &pinned), Outcome::UpToDate);

    let force = Request {
        force: true,
        ..Request::default()
    };
    assert_eq!(plan(&v("0.6.0"), &v("0.6.0"), &force), Outcome::Updated);
}

#[test]
fn release_assets() {
    let t = "x86_64-unknown-linux-musl";
    let r = release(
        "v0.6.0",
        &[
            "apkg-0.6.0-x86_64-unknown-linux-musl.tar.gz",
            "apkg-0.6.0-x86_64-unknown-linux-musl.tar.gz.sha256",
            "apkg-0.6.0-aarch64-apple-darwin.tar.gz",
        ],
    );
    assert_eq!(r.version().unwrap(), v("0.6.0"));
    let (a, c, build) = r.assets_for(t).unwrap();
    assert!(a.name.ends_with(".tar.gz") && c.name.ends_with(".sha256"));
    assert_eq!(build, t);
    // A source build on glibc takes the static musl build.
    let (a, _, build) = r.assets_for("x86_64-unknown-linux-gnu").unwrap();
    assert_eq!(build, t);
    assert_eq!(a.name, "apkg-0.6.0-x86_64-unknown-linux-musl.tar.gz");

    let err = r
        .assets_for("aarch64-apple-darwin")
        .unwrap_err()
        .to_string();
    assert!(err.contains("no checksum"), "{err}");
    let err = r
        .assets_for("riscv64gc-unknown-linux-gnu")
        .unwrap_err()
        .to_string();
    assert!(err.contains("no build for riscv64gc"), "{err}");

    assert_eq!(release("0.6.0", &[]).version().unwrap(), v("0.6.0"));
    assert!(release("nightly", &[]).version().is_err());
}

#[test]
fn checksums() {
    let data = b"hello";
    let hex = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    assert_eq!(
        parse_checksum(&format!("{hex}  apkg.tar.gz\n")).unwrap(),
        hex
    );
    assert_eq!(parse_checksum(&hex.to_uppercase()).unwrap(), hex);
    assert!(parse_checksum("").is_err());
    assert!(parse_checksum("abc apkg.tar.gz").is_err());
    assert!(verify(data, hex).is_ok());
    let err = verify(b"tampered", hex).unwrap_err().to_string();
    assert!(err.contains("does not match"), "{err}");
}

#[test]
fn extracts_binary() {
    let stem = "apkg-0.6.0-x86_64-unknown-linux-musl";
    let tgz = targz(&[
        (&format!("{stem}/README.md"), b"readme", 0o644),
        (&format!("{stem}/apkg"), b"BINARY", 0o755),
    ]);
    assert_eq!(extract_binary(&tgz, stem).unwrap(), b"BINARY");
    let bare = targz(&[("./apkg", b"BARE", 0o755)]);
    assert_eq!(extract_binary(&bare, stem).unwrap(), b"BARE");
    let none = targz(&[("other/apkg", b"X", 0o755)]);
    assert!(extract_binary(&none, stem).is_err());
    assert!(extract_binary(b"not a tarball", stem).is_err());
}

#[cfg(unix)]
#[test]
fn install_checks_the_new_binary_first() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("apkg");
    std::fs::write(&exe, "old").unwrap();
    let script = |ver: &str| format!("#!/bin/sh\necho apkg {ver}\n").into_bytes();

    // Reports the wrong version: nothing changes, no temp files left.
    let err = swap::install(&script("0.0.1"), &exe, &v("0.7.0"))
        .unwrap_err()
        .to_string();
    assert!(err.contains("did not report version 0.7.0"), "{err}");
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // Not executable at all.
    assert!(swap::install(b"\x00garbage", &exe, &v("0.7.0")).is_err());
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
}

#[test]
fn source_urls() {
    let s = Source {
        api: "https://api.github.com".into(),
        repo: "cidrblock/apkg".into(),
        token: None,
    };
    assert_eq!(
        s.release_url(None),
        "https://api.github.com/repos/cidrblock/apkg/releases?per_page=50"
    );
    assert_eq!(
        s.release_url(Some(&v("0.5.0"))),
        "https://api.github.com/repos/cidrblock/apkg/releases/tags/v0.5.0"
    );
    assert!(!TARGET.is_empty());
}

#[test]
fn picks_newest_stable() {
    let mut draft = release("v0.9.0", &[]);
    draft.draft = true;
    let all = vec![
        release("v0.5.0", &[]),
        release("v0.10.0", &[]),
        release("v1.0.0-rc.1", &[]),
        release("nightly", &[]),
        draft,
        release("v0.6.0", &[]),
    ];
    assert_eq!(
        newest(all).unwrap().tag_name,
        "v0.10.0",
        "SemVer order, not string order"
    );
    assert!(newest(vec![release("v1.0.0-rc.1", &[])]).is_none());
    assert!(newest(Vec::new()).is_none());
}

mod prompt_tests {
    use semver::Version;

    use crate::update::prompt::{CHECK_EVERY, Context, SNOOZE, State, is_yes};

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn asks_only_when_interactive() {
        let ok = Context {
            tty: true,
            ..Context::default()
        };
        assert!(ok.should_ask());
        assert!(!Context::default().should_ask(), "not a terminal");
        for c in [
            Context { ci: true, ..ok },
            Context { json: true, ..ok },
            Context {
                disabled: true,
                ..ok
            },
            Context {
                self_update: true,
                ..ok
            },
        ] {
            assert!(!c.should_ask(), "{c:?}");
        }
    }

    #[test]
    fn checks_daily() {
        let s = State {
            checked_at: 1000,
            ..State::default()
        };
        assert!(State::default().check_due(5));
        assert!(!s.check_due(1000 + CHECK_EVERY - 1));
        assert!(s.check_due(1000 + CHECK_EVERY));
        assert!(s.check_due(10), "clock went back");
    }

    #[test]
    fn offers_newer_unless_snoozed() {
        let cur = v("0.7.0");
        let mut s = State {
            latest: Some("0.8.0".into()),
            ..State::default()
        };
        assert_eq!(s.offer(&cur, 50), Some(v("0.8.0")));
        assert_eq!(s.offer(&v("0.8.0"), 50), None);
        assert_eq!(s.offer(&v("0.9.0"), 50), None);
        s.declined = Some("0.8.0".into());
        s.declined_at = 100;
        assert_eq!(s.offer(&cur, 100 + SNOOZE - 1), None);
        assert_eq!(s.offer(&cur, 100 + SNOOZE), Some(v("0.8.0")));
        s.latest = Some("0.9.0".into());
        assert_eq!(
            s.offer(&cur, 101),
            Some(v("0.9.0")),
            "new release asks again"
        );
        s.latest = Some("garbage".into());
        assert_eq!(s.offer(&cur, 101), None);
        assert_eq!(State::default().offer(&cur, 1), None);
    }

    #[test]
    fn answers() {
        for y in ["", "\n", "y", "Y\n", " yes "] {
            assert!(is_yes(y), "{y:?}");
        }
        for n in ["n", "no", "N\n", "later"] {
            assert!(!is_yes(n), "{n:?}");
        }
    }
}
