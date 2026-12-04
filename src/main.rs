use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = apkg::cli::Cli::parse();
    apkg::ui::init(apkg::ui::Mode::detect(cli.verbose));
    apkg::cli::init_tracing(cli.verbose);
    match apkg::cli::run(cli) {
        Ok(code) => code,
        Err(e) => {
            apkg::cli::report_error(&e);
            ExitCode::FAILURE
        }
    }
}
