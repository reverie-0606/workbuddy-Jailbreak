use std::process::ExitCode;

use workbuddy_jailbreak::cli;
use workbuddy_jailbreak::commands;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&argv) {
        Ok(args) => ExitCode::from(commands::dispatch(&args) as u8),
        Err(e) => {
            eprintln!("[ERROR] {e}");
            eprintln!();
            eprint!("{}", cli::USAGE);
            ExitCode::from(1)
        }
    }
}
