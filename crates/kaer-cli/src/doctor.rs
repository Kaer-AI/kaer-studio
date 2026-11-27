//! `kaer-studio doctor`: one line per check — `✓` ok, `!` worth fixing, `✗`
//! broken — each with the fix. Exit 1 when something is broken.

use crate::common::Ctx;
use anyhow::Result;
use kaer_engine::Engine;
use kaer_mcp::{serve_stdio, ClientOptions, McpClient};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Ok,
    Warn,
    Fail,
    Info,
}

struct Report {
    failed: bool,
}

impl Report {
    fn line(&mut self, mark: Mark, what: &str, detail: impl AsRef<str>) {
        let m = match mark {
            Mark::Ok => "✓",
            Mark::Warn => "!",
            Mark::Fail => {
                self.failed = true;
                "✗"
            }
            Mark::Info => "·",
        };
        println!("{m} {what:<10} {}", detail.as_ref());
    }
}

/// Run every check.
pub async fn run(ctx: &Ctx) -> Result<ExitCode> {
    let mut r = Report { failed: false };
    println!("kaer-studio {}", kaer_engine::VERSION);
    let engine = match ctx.open_engine(false) {
        Ok(e) => e,
        Err(e) => {
            r.line(Mark::Fail, "engine", format!("{e} — fix: pass --workspace/--config folders you can write to"));
            return Ok(ExitCode::from(1));
        }
    };
    check_dir(&mut r, "workspace", engine.workspace().root(), "pass --workspace DIR or set KAER_STUDIO_HOME to a writable folder");
    check_dir(&mut r, "config", engine.config().path(), "pass --config DIR or set KAER_STUDIO_CONFIG to a writable folder");
    check_token(&mut r, &engine);
    check_server(&mut r, &engine).await;
    check_ffmpeg(&mut r, &engine).await;
    check_fonts(&mut r, &engine).await;
    check_mcp(&mut r, &engine).await;
    check_skills(&mut r, &engine);
    engine.shutdown().await;
    Ok(if r.failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn check_dir(r: &mut Report, what: &str, dir: &Path, fix: &str) {
    let probe = dir.join(format!(".kaer-doctor-{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            r.line(Mark::Ok, what, dir.display().to_string());
        }
        Err(e) => r.line(Mark::Fail, what, format!("{} is not writable ({e}) — fix: {fix}", dir.display())),
    }
}

fn check_token(r: &mut Report, engine: &Engine) {
    if let Err(e) = engine.token() {
        r.line(Mark::Fail, "token", format!("{} — fix: make the config folder writable", e.to_line()));
        return;
    }
    let path = engine.config().path().join(kaer_store::config::TOKEN_FILE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(&path) {
            Ok(m) if m.permissions().mode() & 0o077 == 0 => r.line(Mark::Ok, "token", format!("{} (private, 0600)", path.display())),
            Ok(m) => r.line(
                Mark::Fail,
                "token",
                format!("{} is readable by others ({:o}) — fix: chmod 600 \"{}\"", path.display(), m.permissions().mode() & 0o777, path.display()),
            ),
            Err(e) => r.line(Mark::Fail, "token", format!("{}: {e}", path.display())),
        }
    }
    #[cfg(not(unix))]
    r.line(Mark::Ok, "token", path.display().to_string());
}

async fn check_server(r: &mut Report, engine: &Engine) {
    let root = engine.workspace().root();
    match kaer_server::find_live(root).await.map(|live| live.info) {
        Some(info) if info.version == kaer_engine::VERSION => {
            r.line(Mark::Ok, "server", format!("running at http://127.0.0.1:{} (v{}, pid {})", info.port, info.version, info.pid))
        }
        Some(info) => r.line(
            Mark::Warn,
            "server",
            format!("running at http://127.0.0.1:{} but it is v{} (this is v{}) — fix: restart the app", info.port, info.version, kaer_engine::VERSION),
        ),
        None if kaer_server::server_file(root).exists() => r.line(
            Mark::Warn,
            "server",
            "server.json is stale (nothing answers) — fix: open the app or run kaer-studio serve (the file is replaced on start)",
        ),
        None => r.line(Mark::Info, "server", "not running — start one: kaer-studio serve, or open the app (agents can also use kaer-studio mcp)"),
    }
}

async fn check_ffmpeg(r: &mut Report, engine: &Arc<Engine>) {
    let e = engine.clone();
    let state = tokio::task::spawn_blocking(move || e.state()).await.ok().and_then(|s| s.ok());
    let path = state.as_ref().and_then(|s| s["ffmpeg"]["path"].as_str().map(str::to_string));
    let Some(path) = path else {
        r.line(
            Mark::Warn,
            "ffmpeg",
            "not found — MP4/WebM export needs it; fix: install ffmpeg (macOS: brew install ffmpeg) or set rendering.ffmpeg_path in settings",
        );
        return;
    };
    let out = tokio::process::Command::new(&path).arg("-version").output().await;
    match out {
        Ok(o) if o.status.success() => {
            let first = String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string();
            let version: String = first.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
            r.line(Mark::Ok, "ffmpeg", format!("{path} ({version})"));
        }
        _ => r.line(Mark::Warn, "ffmpeg", format!("{path} does not run — fix: reinstall ffmpeg or point rendering.ffmpeg_path at a working one")),
    }
}

async fn check_fonts(r: &mut Report, engine: &Arc<Engine>) {
    let e = engine.clone();
    let count = tokio::task::spawn_blocking(move || e.renderer().font_count()).await.unwrap_or(0);
    if count > 0 {
        r.line(Mark::Ok, "fonts", format!("{count} font faces"));
    } else {
        r.line(Mark::Warn, "fonts", "no system fonts found — text renders blank; fix: install fonts (e.g. fonts-dejavu on Linux)");
    }
}

async fn check_mcp(r: &mut Report, engine: &Arc<Engine>) {
    let result = tokio::time::timeout(Duration::from_secs(20), mcp_self_test(engine)).await;
    match result {
        Ok(Ok(n)) if n == kaer_engine::catalog::TOOL_NAMES.len() => r.line(Mark::Ok, "mcp", format!("self-test: initialize + tools/list → {n} tools")),
        Ok(Ok(n)) => r.line(Mark::Fail, "mcp", format!("self-test listed {n} tools, expected {}", kaer_engine::catalog::TOOL_NAMES.len())),
        Ok(Err(e)) => r.line(Mark::Fail, "mcp", format!("self-test failed: {e}")),
        Err(_) => r.line(Mark::Fail, "mcp", "self-test timed out"),
    }
}

/// initialize + tools/list against an in-process MCP server over a pipe.
async fn mcp_self_test(engine: &Arc<Engine>) -> Result<usize> {
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    let (sr, sw) = tokio::io::split(server_io);
    let server = tokio::spawn(serve_stdio(engine.mcp_server(), sr, sw));
    let (cr, cw) = tokio::io::split(client_io);
    let client = McpClient::connect_io(cr, cw, ClientOptions::default()).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    let tools = client.list_tools().await.map_err(|e| anyhow::anyhow!("{e}"))?;
    client.close().await;
    drop(client);
    let _ = tokio::time::timeout(Duration::from_secs(3), server).await;
    Ok(tools.len())
}

fn check_skills(r: &mut Report, engine: &Engine) {
    let rows = engine.skills_for(None, |reg| reg.list());
    let builtin = rows.iter().filter(|s| s.source.as_str() == "builtin").count();
    let user = rows.iter().filter(|s| s.source.as_str() == "user").count();
    if builtin > 0 {
        r.line(Mark::Ok, "skills", format!("{builtin} built-in, {user} user"));
    } else {
        r.line(Mark::Fail, "skills", "no built-in skills — this build is broken; reinstall kaer-studio");
    }
}
