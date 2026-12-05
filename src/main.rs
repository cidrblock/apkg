use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().collect();
    // ade's command line: started as `ade`, or `apkg ade ...`.
    if args.first().is_some_and(|a| apkg::ade::invoked_as_ade(a)) {
        return apkg::ade::main(args);
    }
    if args.get(1).is_some_and(|a| a == "ade") {
        args.remove(0);
        return apkg::ade::main(args);
    }
    let cli = apkg::cli::Cli::parse_from(args);
    apkg::ui::init(apkg::ui::Mode::detect(cli.verbose));
    apkg::cli::init_tracing(cli.verbose);
    let self_update = matches!(cli.command, apkg::cli::Command::SelfUpdate(_));
    if let Some(code) = apkg::update::prompt::maybe_update(cli.json, self_update) {
        return code;
    }
    match apkg::cli::run(cli) {
        Ok(code) => code,
        Err(e) => {
            apkg::cli::report_error(&e);
            ExitCode::FAILURE
        }
    }
}
