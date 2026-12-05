use super::*;
use clap::CommandFactory;

#[test]
fn cli_is_well_formed() {
    Cli::command().debug_assert();
}

#[test]
fn parses_design_document_flags() {
    let cli = Cli::try_parse_from([
        "apkg",
        "build",
        "--path",
        "x",
        "--tag",
        "1.0",
        "--runtime",
        "container",
        "--no-introspect",
    ])
    .unwrap();
    let Command::Build(b) = cli.command else {
        panic!("expected build");
    };
    assert_eq!(b.project.path, PathBuf::from("x"));
    assert_eq!(b.project.runtime, Some(RuntimeMode::Container));
    assert!(b.project.no_introspect);

    let cli = Cli::try_parse_from([
        "apkg",
        "--json",
        "publish",
        "--registry",
        "r.io/p",
        "--tag",
        "2",
        "--dry-run",
    ])
    .unwrap();
    assert!(cli.json);
    let Command::Publish(p) = cli.command else {
        panic!("expected publish");
    };
    assert_eq!(p.registry.registry.as_deref(), Some("r.io/p"));
    assert!(p.dry_run);
    assert!(!p.project.keep_build_dir);

    assert!(Cli::try_parse_from(["apkg", "inspect", "img:1"]).is_ok());
    assert!(Cli::try_parse_from(["apkg", "doctor"]).is_ok());
    assert!(Cli::try_parse_from(["apkg", "build", "--runtime", "bogus"]).is_err());
}

#[test]
fn workspace_resolves_host_runtime_when_requested() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("galaxy.yml"),
        "namespace: acme\nname: net\nversion: 1.0.0\n",
    )
    .unwrap();
    let args = ProjectArgs {
        path: dir.path().to_owned(),
        tag: None,
        runtime: Some(RuntimeMode::Container),
        toolchain_image: Some("img:1".into()),
        no_introspect: false,
        keep_build_dir: false,
        platforms: Vec::new(),
    };
    let (ws, project) = dispatch::workspace(&args).unwrap();
    assert!(matches!(project, Project::Collection(_)));
    assert!(matches!(ws.toolchain, Toolchain::Container { ref image, .. } if image == "img:1"));
}

#[test]
fn workspace_uses_configured_project_type() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("galaxy.yml"),
        "namespace: acme\nname: net\nversion: 1.0.0\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("execution-environment.yml"),
        "version: 3\nimages:\n  base_image:\n    name: quay.io/x/y:1\n",
    )
    .unwrap();
    let args = ProjectArgs {
        path: dir.path().to_owned(),
        tag: None,
        runtime: Some(RuntimeMode::Container),
        toolchain_image: Some("img:1".into()),
        no_introspect: false,
        keep_build_dir: false,
        platforms: Vec::new(),
    };
    let err = dispatch::workspace(&args).unwrap_err().to_string();
    assert!(err.contains("[project] type"), "{err}");
    std::fs::write(dir.path().join("apkg.toml"), "[project]\ntype = \"ee\"\n").unwrap();
    let (_, project) = dispatch::workspace(&args).unwrap();
    assert!(matches!(project, Project::Ee(_)));
}
