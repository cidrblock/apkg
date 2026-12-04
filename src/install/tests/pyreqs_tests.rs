use super::{Entry, collection, collection_with};
use crate::install::pyreqs::extract;

#[test]
fn none_declared() {
    let p = extract(&collection("1.0.0"));
    assert_eq!(p.source, None);
    assert!(p.requires.is_empty());
}

#[test]
fn requirements_txt() {
    let reqs = "# comment\n\
        jmespath>=1.0  # inline comment\n\
        netaddr \\\n    >=0.8\n\
        paramiko ; python_version >= \"3.9\"\n\
        requests[socks]==2.32.0 --hash=sha256:abc\n\
        jmespath>=1.0\n\
        --index-url https://pypi.example/simple\n\
        -e ./local\n\
        https://example.invalid/pkg.whl\n\
        ./vendor/pkg\n\
        mypkg @ https://example.invalid/mypkg.whl\n\
        -r extra/more.txt\n";
    let p = extract(&collection_with(
        "1.0.0",
        &[
            Entry::File("requirements.txt", reqs, 0o644),
            Entry::File(
                "extra/more.txt",
                "ncclient\n-r ../requirements.txt\n",
                0o644,
            ),
        ],
    ));
    // `-r ../requirements.txt` stays inside and is a cycle: read once.
    assert_eq!(p.source.as_deref(), Some("requirements.txt"));
    assert_eq!(
        p.requires,
        [
            "jmespath>=1.0",
            "netaddr >=0.8",
            "paramiko ; python_version >= \"3.9\"",
            "requests[socks]==2.32.0",
            "mypkg @ https://example.invalid/mypkg.whl",
            "ncclient",
        ]
    );
    assert_eq!(p.warnings.len(), 4, "{:?}", p.warnings);
}

#[test]
fn ee_meta_file_wins() {
    let meta = "dependencies:\n  python: meta/requirements.txt\n";
    let p = extract(&collection_with(
        "1.0.0",
        &[
            Entry::File("meta/execution-environment.yml", meta, 0o644),
            Entry::File("meta/requirements.txt", "ncclient\n", 0o644),
            Entry::File("requirements.txt", "ignored\n", 0o644),
        ],
    ));
    assert_eq!(p.source.as_deref(), Some("meta/requirements.txt"));
    assert_eq!(p.requires, ["ncclient"]);
}

#[test]
fn ee_meta_inline_list() {
    let meta = "dependencies:\n  python:\n    - jmespath\n    - netaddr>=0.8\n";
    let p = extract(&collection_with(
        "1.0.0",
        &[Entry::File("meta/execution-environment.yml", meta, 0o644)],
    ));
    assert_eq!(
        p.source.as_deref(),
        Some("meta/execution-environment.yml (inline)")
    );
    assert_eq!(p.requires, ["jmespath", "netaddr>=0.8"]);
}

#[test]
fn ee_meta_missing_file_falls_back() {
    let meta = "dependencies:\n  python: nope.txt\n";
    let p = extract(&collection_with(
        "1.0.0",
        &[
            Entry::File("meta/execution-environment.yml", meta, 0o644),
            Entry::File("requirements.txt", "jmespath\n", 0o644),
        ],
    ));
    assert_eq!(p.source.as_deref(), Some("requirements.txt"));
    assert_eq!(p.requires, ["jmespath"]);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn pyproject_dependencies() {
    let toml = "[project]\nname = \"x\"\ndependencies = [\"jmespath>=1\", \"netaddr\"]\n";
    let p = extract(&collection_with(
        "1.0.0",
        &[Entry::File("pyproject.toml", toml, 0o644)],
    ));
    assert_eq!(p.source.as_deref(), Some("pyproject.toml"));
    assert_eq!(p.requires, ["jmespath>=1", "netaddr"]);
}

#[test]
fn include_outside_collection_is_refused() {
    let p = extract(&collection_with(
        "1.0.0",
        &[Entry::File(
            "requirements.txt",
            "-r ../../etc/x\njmespath\n",
            0o644,
        )],
    ));
    assert_eq!(p.requires, ["jmespath"]);
    assert!(
        p.warnings[0].contains("outside the collection"),
        "{:?}",
        p.warnings
    );
}
