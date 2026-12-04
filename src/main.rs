use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = apkg::cli::Cli::parse();
    apkg::cli::init_tracing(cli.verbose);
    match apkg::cli::run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}
