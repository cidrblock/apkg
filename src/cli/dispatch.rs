//! Subcommand implementations.

use super::*;

/// Run a parsed command line.
pub fn run(cli: Cli) -> Result<ExitCode> {
    let json = cli.json;
    match cli.command {
        Command::Build(args) => print_report(&build(&args)?, json)?,
        Command::Publish(args) => print_report(&publish(&args)?, json)?,
        Command::Inspect(args) => println!("{}", inspect(&args)?),
        Command::Doctor(args) => {
            let report = doctor(&args)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{report}");
            }
            if report.failed() {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print_report(report: &Report, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        print!("{report}");
    }
    Ok(())
}

fn root(path: &Path) -> Result<PathBuf> {
    std::fs::canonicalize(path).with_context(|| format!("project directory {}", path.display()))
}

/// Detect the project and resolve config and toolchain.
pub(super) fn workspace(args: &ProjectArgs) -> Result<(Workspace, Project)> {
    let root = root(&args.path)?;
    let config = Config::load(&root)?;
    let project = detect::detect(&root)?;
    let tool = match project {
        Project::Ee(_) => "ansible-builder",
        Project::Collection(_) => "ansible-galaxy",
    };
    let mode = config.runtime(args.runtime, env(config::ENV_RUNTIME))?;
    let image = config.toolchain_image(
        args.toolchain_image.as_deref(),
        env(config::ENV_TOOLCHAIN_IMAGE),
    );
    let toolchain = Toolchain::resolve(mode, &image, tool, HostFacts::detect(), |t| {
        runner::which(t).is_some()
    })?;
    tracing::info!("toolchain: {toolchain:?}");
    let ws = Workspace {
        root,
        config,
        toolchain,
    };
    Ok((ws, project))
}

fn build(args: &BuildArgs) -> Result<Report> {
    let (ws, project) = workspace(&args.project)?;
    let p = &args.project;
    match &project {
        Project::Collection(c) => {
            let tarball = crate::collection::build(&ws, c)?;
            let info = &tarball.info;
            let mut report = Report::new(
                "collection",
                format!("{}.{}:{}", info.namespace, info.name, info.version),
            );
            report.local = Some(tarball.path.display().to_string());
            report.catalog = Some(
                ws.out_dir()
                    .join(workspace::CATALOG_FILE)
                    .display()
                    .to_string(),
            );
            Ok(report)
        }
        Project::Ee(e) => {
            let registry = args
                .registry
                .as_deref()
                .map(|r| ws.config.registry(Some(r), None, false))
                .transpose()?;
            let built = crate::ee::build(
                &ws,
                e,
                registry.as_ref(),
                p.tag.as_deref(),
                !p.no_introspect,
                p.keep_build_dir,
            )?;
            let mut report = Report::new("ee", built.target.image.clone());
            report.local = Some(built.target.image.clone());
            report.catalog = built.catalog_path.map(|p| p.display().to_string());
            Ok(report)
        }
    }
}

fn publish(args: &PublishArgs) -> Result<Report> {
    let (ws, project) = workspace(&args.project)?;
    let p = &args.project;
    let registry: Registry = ws.config.registry(
        args.registry.registry.as_deref(),
        env(config::ENV_REGISTRY),
        args.registry.insecure,
    )?;
    let rt = runtime()?;
    let report = match &project {
        Project::Collection(c) => {
            let tarball = crate::collection::build(&ws, c)?;
            rt.block_on(crate::collection::publish(
                &ws,
                &tarball,
                &registry,
                p.tag.as_deref(),
                args.dry_run,
            ))?
        }
        Project::Ee(e) => {
            let built = crate::ee::build(
                &ws,
                e,
                Some(&registry),
                p.tag.as_deref(),
                !p.no_introspect,
                p.keep_build_dir,
            )?;
            rt.block_on(crate::ee::publish(&ws, &built, &registry, args.dry_run))?
        }
    };
    if !p.keep_build_dir && !args.dry_run {
        ws.clean()?;
    }
    Ok(report)
}

fn inspect(args: &InspectArgs) -> Result<String> {
    let path = Path::new(&args.target);
    if path.is_file() {
        let tarball = crate::collection::Tarball::read(path)?;
        return Ok(serde_json::to_string_pretty(
            &tarball.catalog(&workspace::now_rfc3339()),
        )?);
    }
    let catalog = crate::ee::introspect(&args.target, args.pull)?;
    Ok(serde_json::to_string_pretty(&catalog)?)
}

fn doctor(args: &DoctorArgs) -> Result<crate::doctor::DoctorReport> {
    let root = root(&args.path)?;
    let config = Config::load(&root)?;
    let image = config.toolchain_image(
        args.toolchain_image.as_deref(),
        env(config::ENV_TOOLCHAIN_IMAGE),
    );
    let registry = config
        .registry(
            args.registry.registry.as_deref(),
            env(config::ENV_REGISTRY),
            args.registry.insecure,
        )
        .ok();
    Ok(runtime()?.block_on(crate::doctor::run(&image, registry.as_ref())))
}
