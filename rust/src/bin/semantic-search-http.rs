//! HTTP server: REST endpoints and MCP on one port.

use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;
use semantic_search::{http, logging, scopes::ScopeMap, VERSION};

/// Unified HTTP server: REST endpoints + MCP-over-HTTP on one port
#[derive(Parser)]
#[command(name = "semantic-search-http", disable_version_flag = true)]
struct Args {
    /// Show the version and exit
    #[arg(short = 'V', long)]
    version: bool,
    /// Host to bind
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// Port to bind
    #[arg(long, default_value_t = 8321)]
    port: u16,
}

fn run(args: &Args) -> Result<()> {
    let (file, source) = ScopeMap::location()?;
    log::info!("Scope map: {} (source: {source})", file.display());
    let scopes = ScopeMap::load(&file)
        .and_then(|map| map.validate().map(|()| map))
        .context("Invalid scope map")?;
    let runtime = tokio::runtime::Runtime::new()?;
    let served = runtime.block_on(http::serve(scopes, &args.host, args.port));
    // Do not wait for a build that is still running in a thread.
    runtime.shutdown_background();
    served
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.version {
        println!("semantic-search-http v{VERSION}");
        return ExitCode::SUCCESS;
    }
    if let Err(e) = logging::init() {
        eprintln!("Error: {e:#}");
        return ExitCode::FAILURE;
    }
    let result = run(&args);
    if let Err(e) = &result {
        log::error!("{e:#}");
    }
    std::process::exit(i32::from(result.is_err()));
}
