//! Subcommand implementations.

use super::*;

/// Run a parsed command line.
pub fn run(cli: Cli) -> Result<ExitCode> {
    let json = cli.json;
    match cli.command {
        Command::Build(args) => print_report(&build(&args)?, json)?,
        Command::Publish(args) => print_report(&publish(&args)?, json)?,
        Command::Inspect(args) => println!("{}", inspect(&args)?),
        Command::Index(args) => print_report(&index(&args)?, json)?,
        Command::Install(args) => {
            let report = install(&args)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{report}");
            }
        }
        Command::List(args) => {
            let inv = scan(&args)?;
            let report = crate::manage::list::report(
                &inv,
                crate::manage::shadows(&inv, &std::env::current_dir()?),
            );
            emit(&report, json)?;
        }
        Command::Tree(args) => {
            let inv = scan(&args.location)?;
            emit(&crate::manage::tree::report(&inv, &args.collections)?, json)?;
        }
        Command::Check(args) => {
            let report = check(&args)?;
            emit(&report, json)?;
            if report.failed() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Uninstall(args) => {
            let inv = scan(&args.location)?;
            let installer = crate::install::venv::Installer::select(args.installer)?;
            let report = crate::manage::uninstall::run(
                &inv,
                &args.collections,
                args.force,
                args.dry_run,
                &installer,
            )?;
            emit(&report, json)?;
        }
        Command::SelfUpdate(args) => {
            let report = self_update(&args)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{report}");
            }
        }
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

/// Print a report as JSON or with its `Display`.
fn emit<T: serde::Serialize + std::fmt::Display>(report: &T, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        print!("{report}");
    }
    Ok(())
}

fn scan(args: &LocationArgs) -> Result<crate::inventory::Inventory> {
    let location = crate::manage::location(
        args.venv.as_deref(),
        args.collections_path.as_deref(),
        std::env::var("VIRTUAL_ENV").ok().as_deref(),
        &std::env::current_dir()?,
    )?;
    crate::inventory::Inventory::scan(location)
}

pub(crate) fn check(args: &CheckArgs) -> Result<crate::manage::check::CheckReport> {
    use crate::manage::check;
    let inv = scan(&args.location)?;
    let shadows = crate::manage::shadows(&inv, &std::env::current_dir()?);
    let mut report = check::collections(&inv, &shadows);
    for s in shadows {
        report.warnings.push(format!(
            "{} is shadowed: ansible-core uses {} {} instead",
            s.fqcn,
            s.path.display(),
            s.version.as_deref().unwrap_or("")
        ));
    }
    if let (crate::inventory::Location::Venv(venv), false) = (&inv.location, args.no_python) {
        let installer = crate::install::venv::Installer::select(args.installer)?;
        let cmd = check::python_command(&installer, &crate::install::venv::python(venv));
        match cmd.probe() {
            Some((true, _)) => {}
            Some((false, out)) => {
                for line in check::python_problems(&out) {
                    report.problems.push(check::Problem {
                        collection: None,
                        message: line,
                    });
                }
            }
            None => report.warnings.push(format!(
                "could not run {}; Python requirements not checked",
                cmd.short_name()
            )),
        }
    }
    Ok(report)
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
    crate::ui::set_log_dir(&root.join(workspace::OUT_DIR));
    let ws = Workspace {
        root,
        config,
        toolchain,
    };
    Ok((ws, project))
}

/// Platforms from flags, else `[ee] platforms`; empty means native.
fn platforms(flags: &[String], config: &Config) -> Result<Vec<Platform>> {
    if flags.is_empty() {
        Platform::parse_list(&config.ee.platforms)
    } else {
        Platform::parse_list(flags)
    }
}

fn no_platform_flag_for_collections(p: &ProjectArgs) -> Result<()> {
    if !p.platforms.is_empty() {
        anyhow::bail!("--platform applies only to execution environments");
    }
    Ok(())
}

fn build(args: &BuildArgs) -> Result<Report> {
    let (ws, project) = workspace(&args.project)?;
    let p = &args.project;
    match &project {
        Project::Collection(c) => {
            no_platform_flag_for_collections(p)?;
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
                &platforms(&p.platforms, &ws.config)?,
                !p.no_introspect,
                p.keep_build_dir,
            )?;
            let mut report = Report::new("ee", built.target.image.clone());
            built.describe(&mut report);
            Ok(report)
        }
    }
}

fn publish(args: &PublishArgs) -> Result<Report> {
    let (ws, project) = workspace(&args.project)?;
    let p = &args.project;
    let registry = || -> Result<Registry> {
        ws.config.registry(
            args.registry.registry.as_deref(),
            env(config::ENV_REGISTRY),
            args.registry.insecure,
        )
    };
    let rt = runtime()?;
    let report = match &project {
        Project::Collection(c) => {
            no_platform_flag_for_collections(p)?;
            // --server alone targets Galaxy only; with an explicit
            // --registry it targets both.
            let galaxy = args
                .server
                .as_deref()
                .map(|name| -> Result<crate::collection::GalaxyTarget> {
                    let inputs = crate::galaxy::ansible_cfg::Inputs::from_env(&ws.root)?;
                    Ok(crate::collection::GalaxyTarget {
                        server: crate::galaxy::ansible_cfg::select(&inputs, name)?,
                        wait: !args.no_wait,
                        timeout: std::time::Duration::from_secs(args.import_timeout),
                    })
                })
                .transpose()?;
            let to_registry = galaxy.is_none() || args.registry.registry.is_some();
            let registry = to_registry.then(registry).transpose()?;
            let tarball = crate::collection::build(&ws, c)?;
            let mut report = match &registry {
                Some(r) => rt.block_on(crate::collection::publish(
                    &ws,
                    &tarball,
                    r,
                    p.tag.as_deref(),
                    args.dry_run,
                ))?,
                None => {
                    let mut r = Report::new(
                        "collection",
                        format!(
                            "{}.{} {}",
                            tarball.info.namespace, tarball.info.name, tarball.info.version
                        ),
                    );
                    r.local = Some(tarball.path.display().to_string());
                    r
                }
            };
            if let Some(g) = &galaxy {
                rt.block_on(crate::collection::publish_galaxy(
                    &tarball,
                    g,
                    args.dry_run,
                    &mut report,
                ))?;
            }
            report
        }
        Project::Ee(e) => {
            if args.server.is_some() {
                anyhow::bail!("--server publishes collections; EEs go to a registry");
            }
            let registry = registry()?;
            let built = crate::ee::build(
                &ws,
                e,
                Some(&registry),
                p.tag.as_deref(),
                &platforms(&p.platforms, &ws.config)?,
                !p.no_introspect,
                p.keep_build_dir,
            )?;
            rt.block_on(crate::ee::publish(
                &ws,
                &built,
                &registry,
                args.dry_run,
                !args.no_index,
            ))?
        }
    };
    if !p.keep_build_dir && !args.dry_run {
        ws.clean()?;
    }
    Ok(report)
}

fn index(args: &IndexArgs) -> Result<Report> {
    let root = root(&args.path)?;
    let config = Config::load(&root)?;
    let registry = config.registry(
        args.registry.registry.as_deref(),
        env(config::ENV_REGISTRY),
        args.registry.insecure,
    )?;
    let platforms = platforms(&args.platforms, &config)?;
    runtime()?.block_on(crate::ee::publish_index_from_registry(
        &config,
        &root,
        &registry,
        args.tag.as_deref(),
        &platforms,
        args.dry_run,
    ))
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
    let platforms = platforms(&args.platforms, &config)?;
    Ok(runtime()?.block_on(crate::doctor::run(&image, registry.as_ref(), &platforms)))
}

pub(crate) fn install(args: &InstallArgs) -> Result<crate::install::InstallReport> {
    use crate::install::{self, Options, cache::Cache, target::Target};
    let mut targets = args
        .targets
        .iter()
        .map(|t| Target::parse(t))
        .collect::<Result<Vec<_>>>()?;
    let mut warnings = Vec::new();
    for file in &args.requirements {
        let reqs = install::requirements::read(file)?;
        targets.extend(reqs.targets);
        warnings.extend(
            reqs.warnings
                .into_iter()
                .map(|w| format!("{}: {w}", file.display())),
        );
    }
    for raw in &args.editable {
        targets.push(Target::editable(raw)?);
    }
    // apkg.toml is optional here: install works from any directory.
    let config = Config::load(&args.path)?;
    // A registry is needed only for the `ns.name` / `ee:` shorthands, but a
    // bad --registry value is still an error.
    let registry = match config.registry(
        args.registry.registry.as_deref(),
        env(config::ENV_REGISTRY),
        args.registry.insecure,
    ) {
        Ok(r) => Some(r),
        Err(_) if args.registry.registry.is_none() => None,
        Err(e) => return Err(e),
    };
    let explicit = args.collections_path.is_some() || args.wheel_dir.is_some();
    let cwd = std::env::current_dir()?;
    let mut create_venv = args.venv.is_some();
    let venv = match &args.venv {
        Some(v) => Some(v.clone()),
        None if explicit => None,
        None => {
            match install::venv::default_venv(std::env::var("VIRTUAL_ENV").ok().as_deref(), &cwd) {
                Some(v) => Some(v),
                // A local checkout is development work: make ./.venv, as ade
                // does.
                None if targets.iter().any(Target::is_local_dir) => {
                    create_venv = true;
                    Some(cwd.join(".venv"))
                }
                None => None,
            }
        }
    };
    let ansible_core = match &args.ansible_core {
        Some(raw) => install::core::requirement(raw)?,
        None => Some("ansible-core".to_owned()),
    };
    let mut with = args
        .with
        .iter()
        .map(|w| install::core::check_with(w))
        .collect::<Result<Vec<_>>>()?;
    if args.seed {
        with.push(install::core::SEED.to_owned());
    }
    let venv_only = args.python.is_some()
        || args.ansible_core.is_some()
        || !args.with.is_empty()
        || args.seed
        || args.system_site_packages;
    if venv.is_none() && venv_only {
        anyhow::bail!(
            "--python, --ansible-core, --with, --seed and --system-site-packages \
             need a virtualenv: add --venv <dir>"
        );
    }
    let opts = Options {
        collections_path: args.collections_path.clone(),
        wheel_dir: args.wheel_dir.clone(),
        venv,
        create_venv,
        no_deps: args.no_deps,
        force: args.force,
        dry_run: args.dry_run,
        insecure: args.registry.insecure,
        server: args.server.clone(),
        create: install::venv::Create {
            python: args.python.clone(),
            system_site_packages: args.system_site_packages,
        },
        installer: args.installer,
        ansible_core,
        with,
        system_check: !args.no_system_check,
        isolation: args.isolation,
    };
    let cache = Cache::from_env()?;
    crate::ui::set_log_dir(&cache.root);
    let mut report = runtime()?.block_on(install::install(
        &config,
        registry.as_ref(),
        &targets,
        &opts,
        &cache,
    ))?;
    report.warnings.splice(0..0, warnings);
    Ok(report)
}

fn self_update(args: &SelfUpdateArgs) -> Result<crate::update::UpdateReport> {
    let exe = std::env::current_exe().context("finding the running apkg")?;
    // Replace the real file, not a symlink pointing at it.
    let exe = exe.canonicalize().unwrap_or(exe);
    if !args.check && crate::update::pypi::installed_by_pypi(&exe) {
        anyhow::bail!(
            "apkg was installed from PyPI ({}); update it with {}",
            crate::update::pypi::DIST,
            crate::update::pypi::HOW
        );
    }
    let req = crate::update::Request {
        version: args.version.clone(),
        check: args.check,
        force: args.force,
    };
    runtime()?.block_on(crate::update::run(
        &crate::update::Source::from_env(),
        &req,
        &exe,
    ))
}
