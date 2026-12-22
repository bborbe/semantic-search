//! One-shot search and duplicate detection on the command line.

use std::process::ExitCode;

use semantic_search::{cli, logging, VERSION};

const USAGE: &str = "\
Usage: semantic-search <command> [options]

Commands:
  search       Search for related notes (one-shot)
  duplicates   Find duplicate notes (one-shot)

Examples:
  semantic-search search kubernetes deployment
  semantic-search duplicates path/to/note.md";

fn main() -> ExitCode {
    if let Err(e) = logging::init() {
        eprintln!("Error: {e:#}");
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("Error: no subcommand given.\n\n{USAGE}");
        return ExitCode::FAILURE;
    };
    if command == "--version" || command == "-V" {
        println!("semantic-search v{VERSION}");
        return ExitCode::SUCCESS;
    }
    match cli::run(command, rest) {
        Some(Ok(0)) => ExitCode::SUCCESS,
        Some(Ok(_)) => ExitCode::FAILURE,
        Some(Err(e)) => {
            log::error!("{e:#}");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("Error: unknown subcommand '{command}'.\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}
