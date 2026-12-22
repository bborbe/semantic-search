//! MCP server over stdio, and the one-shot commands.

use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use rmcp::ServiceExt;
use semantic_search::mcp::{Source, Tools};
use semantic_search::{cli, http, logging, service::Service, VERSION};

const USAGE: &str = "\
Usage: semantic-search-mcp <command>

Commands:
  serve        Start stdio MCP server (for Claude Code)
  search       Search for related notes (one-shot)
  duplicates   Find duplicate notes (one-shot)

Examples:
  semantic-search-mcp serve
  semantic-search-mcp search kubernetes deployment
  semantic-search-mcp duplicates path/to/note.md

Note: this binary runs stdio MCP only. For HTTP (REST + MCP-over-HTTP),
use `semantic-search-http`. For one-shot CLI, use `semantic-search`.";

async fn serve() -> Result<()> {
    let roots = std::env::var("CONTENT_PATH").unwrap_or_else(|_| "./content".into());
    log::info!("Starting the MCP server");
    let service = Service::default();
    let source = Source::Stdio(service.clone(), Arc::new(cli::content_roots(&roots)));
    let running = Tools(source)
        .serve(rmcp::transport::stdio())
        .await
        .context("the MCP handshake failed")?;
    tokio::select! {
        ended = running.waiting() => drop(ended.context("the MCP server failed")?),
        stopped = http::stop_signal() => stopped?,
    }
    tokio::task::spawn_blocking(move || service.save())
        .await
        .context("the last save failed")
}

fn main() -> ExitCode {
    if let Err(e) = logging::init() {
        eprintln!("Error: {e:#}");
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("Error: no subcommand given. Did you mean 'serve'?");
        eprintln!("  When wired into Claude Code via 'claude mcp add', the command must end with 'serve'.\n");
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let result = match command.as_str() {
        "--version" | "-V" => {
            println!("semantic-search-mcp v{VERSION}");
            return ExitCode::SUCCESS;
        }
        "serve" => tokio::runtime::Runtime::new()
            .context("cannot start the runtime")
            .and_then(|runtime| {
                let served = runtime.block_on(serve());
                // Do not wait for the thread that reads stdin, or for a build.
                runtime.shutdown_background();
                served
            })
            .map(|()| 0),
        other => match cli::run(other, rest) {
            Some(result) => result,
            None => {
                eprintln!("Error: unknown subcommand '{other}'.\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
    };
    let code = result.unwrap_or_else(|e| {
        log::error!("{e:#}");
        1
    });
    std::process::exit(code);
}
