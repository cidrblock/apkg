use std::path::Path;

use clap::Parser;

use super::args::AdeCli;
use super::*;

/// Parse an ade command line and translate it, with `env`.
fn apkg(line: &str, env: &Env, cwd: &Path) -> Result<Vec<String>> {
    let argv = std::iter::once("ade").chain(line.split_whitespace());
    let cli = AdeCli::try_parse_from(argv).map_err(|e| anyhow::anyhow!("{e}"))?;
    let res = Resolved::new(&cli.common, env);
    translate(&cli.command.expect("command"), &res, env, cwd)
}

fn line(line: &str) -> String {
    let t = tempfile::tempdir().unwrap();
    apkg(line, &Env::default(), t.path()).unwrap()[1..].join(" ")
}

#[test]
fn tox_ansible_install() {
    // tox-ansible's two commands (VIRTUAL_ENV unset in the test env).
    assert_eq!(
        line("install -e --venv /e --acv 2.19 --no-seed --im none ."),
        "install --venv=/e --editable=. --ansible-core=2.19 --installer=auto --isolation=none"
    );
    let t = tempfile::tempdir().unwrap();
    let req = t.path().join("requirements.yml");
    std::fs::write(&req, "collections: []\n").unwrap();
    let got = apkg(
        &format!(
            "install -r {} --venv /e --acv devel --no-seed --im none",
            req.display()
        ),
        &Env::default(),
        t.path(),
    )
    .unwrap();
    assert_eq!(got[3], format!("--requirements-file={}", req.display()));
    assert!(got.contains(&"--ansible-core=devel".to_owned()));
}

#[test]
fn vscode_install_has_ade_defaults() {
    assert_eq!(
        line("install --venv /c/.venv --editable . --no-ansi -vv --im=cfg"),
        "-v -v install --venv=/c/.venv --editable=. --seed --installer=auto --isolation=cfg"
    );
}

#[test]
fn collections_go_after_dashdash_with_specifiers() {
    assert_eq!(
        line("install ansible.utils>=5.0 cisco.ios --adtv 25.4.0 -p 3.12 --ssp --no-uv"),
        "install --venv=.venv --python=3.12 --with=ansible-dev-tools==25.4.0 \
         --system-site-packages --installer=pip --isolation=cfg -- ansible.utils>=5.0 cisco.ios"
    );
}

#[test]
fn environment_variables() {
    let env = Env {
        ade_seed: Some("false".into()),
        ade_uv: Some("0".into()),
        ade_verbose: Some("1".into()),
        no_color: Some("1".into()),
        virtual_env: Some("/active".into()),
    };
    let t = tempfile::tempdir().unwrap();
    let got = apkg("install a.b", &env, t.path()).unwrap()[1..].join(" ");
    assert_eq!(
        got,
        "-v install --venv=/active --installer=pip --isolation=cfg -- a.b"
    );
    // Flags win over the environment.
    let got = apkg("install --seed --uv a.b", &env, t.path()).unwrap();
    assert!(got.contains(&"--seed".to_owned()) && got.contains(&"--installer=auto".to_owned()));
    let cli = AdeCli::try_parse_from(["ade", "list"]).unwrap();
    assert!(!Resolved::new(&cli.common, &env).ansi);
}

#[test]
fn ade_sanity_errors() {
    let t = tempfile::tempdir().unwrap();
    let err = |l: &str| apkg(l, &Env::default(), t.path()).unwrap_err().to_string();
    assert!(err("install -e a b").contains("single collection specifier"));
    assert!(err("install").contains("specifier or a requirements file"));
    assert!(err("install -r nope.yml").contains("Requirements file not found"));
    assert!(err("uninstall").contains("nothing to uninstall"));
    assert!(err("install --im cfgx a.b").contains("cfgx"));
}

#[test]
fn global_options_parse_anywhere() {
    for l in [
        "--no-ansi --lf /tmp/x.log --ll debug --la false list",
        "list --log-file /tmp/x.log --log-level info --log-append true --no-uv",
        "check --cpi --ssp",
        "tree -vvv",
        "inspect --venv /v",
    ] {
        let t = tempfile::tempdir().unwrap();
        apkg(l, &Env::default(), t.path()).unwrap_or_else(|e| panic!("{l}: {e}"));
    }
    assert_eq!(line("list --venv /v"), "list --venv=/v");
    assert_eq!(line("check --no-uv"), "check --venv=.venv --installer=pip");
}

#[test]
fn uninstall_names_from_specifiers_paths_and_files() {
    let t = tempfile::tempdir().unwrap();
    let co = t.path().join("co");
    std::fs::create_dir(&co).unwrap();
    std::fs::write(
        co.join("galaxy.yml"),
        "namespace: my\nname: coll\nversion: 1.0.0\n",
    )
    .unwrap();
    let req = t.path().join("req.yml");
    std::fs::write(
        &req,
        "collections:\n  - name: ansible.utils\n    version: '>=5'\n  - cisco.ios\n  - name: https://x/y.tar.gz\n",
    )
    .unwrap();
    let got = apkg(
        &format!("uninstall a.b>=1.0 co[test] -r {}", req.display()),
        &Env::default(),
        t.path(),
    )
    .unwrap()[1..]
        .join(" ");
    assert_eq!(
        got,
        "uninstall --venv=.venv --installer=auto -- a.b my.coll ansible.utils cisco.ios"
    );
}

#[test]
fn every_translation_parses_as_apkg() {
    let t = tempfile::tempdir().unwrap();
    for l in [
        "install -e --venv /e --acv 2.19 --no-seed --im none .",
        "install ansible.utils>=5.0 --adtv 25.4.0 -p 3.12 --ssp --no-uv --im restrictive",
        "install --seed a.b",
        "list",
        "tree",
        "check --no-uv",
        "uninstall a.b c.d",
    ] {
        let argv = apkg(l, &Env::default(), t.path()).unwrap();
        crate::cli::Cli::try_parse_from(&argv).unwrap_or_else(|e| panic!("{l} -> {argv:?}: {e}"));
    }
}

#[test]
fn started_as_ade() {
    assert!(invoked_as_ade("ade".as_ref()));
    assert!(invoked_as_ade("/usr/bin/ade".as_ref()));
    assert!(invoked_as_ade("C:\\bin\\ade.exe".as_ref()) || cfg!(not(windows)));
    assert!(!invoked_as_ade("apkg".as_ref()));
    assert!(!invoked_as_ade("/x/ade-tools".as_ref()));
}

#[test]
fn env_bools() {
    for (v, want) in [
        ("yes", Some(true)),
        ("0", Some(false)),
        ("False", Some(false)),
        ("x", None),
    ] {
        assert_eq!(env_bool(Some(v)), want, "{v}");
    }
    assert!(pair(false, false, None, true));
    assert!(!pair(true, true, Some("1"), true));
}
