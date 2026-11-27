//! `kaer-studio serve`: the engine and the local server, headless, until
//! Ctrl-C (or SIGTERM), then a graceful shutdown.

use crate::common::{kaer_err, open_browser, stop_signal, Ctx};
use anyhow::Result;
use kaer_server::{serve, ServeOptions};
use std::path::PathBuf;
use std::process::ExitCode;

/// Run the server in the foreground.
pub async fn run(ctx: &Ctx, port: Option<u16>, ui: Option<PathBuf>, open: bool) -> Result<ExitCode> {
    let root = ctx.workspace_root()?;
    if let Some(live) = kaer_server::find_live(&root).await {
        eprintln!(
            "Kaer Studio is already running for {} at http://127.0.0.1:{} (pid {}).\nOpen it with `kaer-studio open`, connect to it, or stop it first.",
            root.display(),
            live.info.port,
            live.info.pid
        );
        return Ok(ExitCode::from(1));
    }
    let engine = ctx.open_engine(true)?;
    engine.start().await;
    let stop = stop_signal();
    let server = serve(engine.clone(), ServeOptions { port, ui_dir: ui, write_server_file: true }).await.map_err(kaer_err)?;
    let token = server.token();
    println!("Kaer Studio {} · workspace {}", engine.version(), engine.workspace().root().display());
    println!("  open  {}  (one-time sign-in link for you, not for agents; later: kaer-studio open)", server.auth_url());
    println!("  mcp   {}", server.mcp_url());
    println!("  add   claude mcp add --transport http kaer-studio {} --header \"Authorization: Bearer {token}\"", server.mcp_url());
    println!("        (or: claude mcp add kaer-studio -- kaer-studio mcp — joins this server, survives port/token changes)");
    println!("Ctrl-C to stop.");
    if open {
        if let Err(e) = open_browser(&server.auth_url()) {
            eprintln!("could not open a browser ({e}); open the link above");
        }
    }
    tokio::select! {
        _ = stop => {}
        _ = server.wait() => {}
    }
    eprintln!("stopping…");
    server.shutdown().await;
    engine.shutdown().await;
    Ok(ExitCode::SUCCESS)
}
