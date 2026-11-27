//! `kaer-studio`: run Kaer Studio headless (`serve`), open it in the browser
//! (`open`), as an MCP server on stdio (`mcp`), or call its tools from scripts
//! (`call`, `render`, `export`); plus `skills`, `doctor` and `connect`. stdout
//! is data (for `mcp`, the protocol); logs go to stderr.

mod call;
mod cli;
mod common;
mod connect;
mod doctor;
mod mcp;
mod open;
mod serve;
mod skills;

use clap::Parser;
use cli::{Cli, Command};
use common::Ctx;
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let cli = Cli::parse();
    common::init_tracing(cli.verbose);
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("kaer-cli").build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: could not start the async runtime: {e}");
            return ExitCode::from(1);
        }
    };
    let result = runtime.block_on(run(cli));
    // stdin readers live on blocking threads; do not wait for them forever.
    runtime.shutdown_timeout(Duration::from_millis(500));
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let ctx = Ctx { workspace: cli.workspace, config: cli.config };
    match cli.command {
        Command::Serve { port, ui, open } => serve::run(&ctx, port, ui, open).await,
        Command::Open { print } => open::run(&ctx, print).await,
        Command::Mcp { agent } => mcp::run(&ctx, agent).await,
        Command::Call { tool, args, project, scene, json, out } => {
            let mut map = call::read_args(args.as_deref()).await?;
            call::put(&mut map, "project", project.map(Into::into));
            call::put(&mut map, "scene", scene.map(Into::into));
            call::run(&ctx, &tool, map, json, &call::ImageDest { dir: out, file: None }).await
        }
        Command::Render { scene, project, frame, size, out } => call::render(&ctx, scene, project, frame, size, out).await,
        Command::Export { kind, scene, project, out, wait } => call::export(&ctx, kind, scene, project, out, wait).await,
        Command::Skills { cmd } => skills::run(&ctx, cmd),
        Command::Doctor => doctor::run(&ctx).await,
        Command::Connect { client, write } => connect::run(&ctx, client, write).await,
    }
}
