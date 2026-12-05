//! Unit tests for `apkg install`. Helpers here build collection tarballs
//! in memory; the topic modules below use them.

use super::archive::Archive;

mod archive_tests;
mod env_tests;
mod extract_tests;
mod local_copy_tests;
mod local_tests;
mod pyreqs_tests;
mod requirements_tests;
mod resolve_tests;
mod source_tests;
mod target_tests;
mod venv_tests;
mod wheel_tests;

pub(super) enum Entry<'a> {
    File(&'a str, &'a str, u32),
    Symlink(&'a str, &'a str),
}

pub(super) fn manifest(ns: &str, name: &str, version: &str) -> String {
    serde_json::json!({
        "collection_info": {
            "namespace": ns, "name": name, "version": version,
            "authors": ["A. Author"], "readme": "README.md",
            "description": "Test\ncollection", "license": ["MIT"],
            "tags": ["net"], "dependencies": {"ansible.utils": ">=2.0.0"},
            "repository": "https://example.invalid/r",
        },
        "format": 1
    })
    .to_string()
}

pub(super) fn tarball(entries: &[Entry<'_>]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for e in entries {
        let mut h = tar::Header::new_gnu();
        match e {
            Entry::File(path, data, mode) => {
                h.set_entry_type(tar::EntryType::Regular);
                h.set_size(data.len() as u64);
                h.set_mode(*mode);
                // Write the name raw so tests can build hostile paths
                // that `append_data` would refuse.
                let name = h.as_old_mut().name.as_mut();
                name[..path.len()].copy_from_slice(path.as_bytes());
                h.set_cksum();
                tar.append(&h, data.as_bytes()).unwrap();
            }
            Entry::Symlink(path, target) => {
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                tar.append_link(&mut h, path, target).unwrap();
            }
        }
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// `acme.demo` at `version` with a README, an executable module, and
/// `extra` entries.
pub(super) fn collection_with(version: &str, extra: &[Entry<'_>]) -> Archive {
    let m = manifest("acme", "demo", version);
    let mut entries = vec![
        Entry::File("MANIFEST.json", &m, 0o644),
        Entry::File("README.md", "# Demo\n", 0o644),
        Entry::File("plugins/modules/ping.py", "print('pong')\n", 0o755),
    ];
    for e in extra {
        entries.push(match e {
            Entry::File(p, d, m) => Entry::File(p, d, *m),
            Entry::Symlink(p, t) => Entry::Symlink(p, t),
        });
    }
    Archive::from_bytes(&tarball(&entries)).unwrap()
}

pub(super) fn collection(version: &str) -> Archive {
    collection_with(version, &[])
}
