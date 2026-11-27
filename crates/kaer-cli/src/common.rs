//! Shared CLI plumbing: workspace/config resolution, opening the engine,
//! finding the live server, tracing (stderr only) and small output helpers.

use anyhow::{anyhow, Result};
use kaer_core::KaerError;
use kaer_engine::{Engine, EngineOptions};
use kaer_store::{ConfigDir, ServerInfo, Workspace};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Global options every command shares.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    /// `--workspace`.
    pub workspace: Option<PathBuf>,
    /// `--config`.
    pub config: Option<PathBuf>,
}

impl Ctx {
    /// Engine options for this invocation (system fonts on; they load lazily).
    pub fn engine_options(&self, connections: bool) -> EngineOptions {
        EngineOptions { workspace: self.workspace.clone(), config: self.config.clone(), connections, ..EngineOptions::default() }
    }

    /// Open an in-process engine.
    pub fn open_engine(&self, connections: bool) -> Result<Arc<Engine>> {
        Engine::open(self.engine_options(connections)).map_err(kaer_err)
    }

    /// The config folder: `--config`, else `KAER_STUDIO_CONFIG`, else the OS default.
    pub fn config_dir(&self) -> Result<PathBuf> {
        match &self.config {
            Some(p) => Ok(p.clone()),
            None => ConfigDir::default_path().map_err(kaer_err),
        }
    }

    /// The workspace root, resolved like the engine does: `--workspace`, else
    /// the `workspace` setting, else `KAER_STUDIO_HOME`, else `~/Kaer Studio`.
    pub fn workspace_root(&self) -> Result<PathBuf> {
        if let Some(w) = &self.workspace {
            return Ok(w.clone());
        }
        if let Ok(cfg) = ConfigDir::open(self.config_dir()?) {
            if let Ok(Some(w)) = cfg.load_settings().map(|s| s.workspace) {
                return Ok(w);
            }
        }
        Workspace::default_root().map_err(kaer_err)
    }

    /// The live app/server for this workspace, if any: what scripts and agents
    /// need (port, bearer token), without the person's launch key.
    pub async fn live(&self) -> Option<ServerInfo> {
        let root = self.workspace_root().ok()?;
        kaer_server::find_live(&root).await.map(|live| live.info)
    }

    /// The global flags to repeat when spawning `kaer-studio` again (absolute paths).
    pub fn global_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(w) = &self.workspace {
            out.push("--workspace".to_string());
            out.push(absolute(w).display().to_string());
        }
        if let Some(c) = &self.config {
            out.push("--config".to_string());
            out.push(absolute(c).display().to_string());
        }
        out
    }
}

/// An engine error as an anyhow error (its one-line form with the hint).
pub fn kaer_err(e: KaerError) -> anyhow::Error {
    anyhow!(e.to_line())
}

/// `p` made absolute against the current directory.
pub fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf())
    }
}

/// The path of this binary (for client configs that spawn it).
pub fn exe_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "kaer-studio".to_string())
}

/// Hand a URL to the default browser (best effort: an error means no opener
/// could be started, not that the page loaded).
pub fn open_browser(url: &str) -> std::io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map(drop)
}

/// Resolves on Ctrl-C, or SIGTERM: time for a graceful shutdown. The handlers
/// are installed by this call, not on the first poll, so call it before the
/// process announces itself (`server.json`) and no early signal is lost.
#[cfg(unix)]
pub fn stop_signal() -> impl std::future::Future<Output = ()> {
    use tokio::signal::unix::{signal, SignalKind};
    let interrupt = signal(SignalKind::interrupt()).ok();
    let terminate = signal(SignalKind::terminate()).ok();
    async move {
        tokio::select! {
            _ = next_signal(interrupt) => {}
            _ = next_signal(terminate) => {}
        }
    }
}

/// Resolves on Ctrl-C: time for a graceful shutdown.
#[cfg(not(unix))]
pub fn stop_signal() -> impl std::future::Future<Output = ()> {
    async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// The next delivery on `stream`; never without a handler.
#[cfg(unix)]
async fn next_signal(stream: Option<tokio::signal::unix::Signal>) {
    match stream {
        Some(mut s) => {
            s.recv().await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// HTTP client for the local server (no proxies; quick connect).
pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| anyhow!("could not start an HTTP client: {e}"))
}

/// Logging to stderr: warnings by default, `-v` debug for Kaer crates, `-vv` trace.
/// Without `-v`, `RUST_LOG` is honoured.
pub fn init_tracing(verbose: u8) {
    use tracing_subscriber::EnvFilter;
    let filter = match verbose {
        0 => EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,fontdb=error")),
        1 => EnvFilter::new("info,kaer_engine=debug,kaer_server=debug,kaer_mcp=debug,kaer_studio=debug"),
        _ => EnvFilter::new("trace"),
    };
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).with_target(verbose > 0).try_init();
}

/// File extension for an image MIME type.
pub fn ext_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        _ => "bin",
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    kaer_core::model::now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_workspace_wins() {
        let ctx = Ctx { workspace: Some(PathBuf::from("/w")), config: None };
        assert_eq!(ctx.workspace_root().unwrap(), PathBuf::from("/w"));
        assert_eq!(ctx.global_args(), vec!["--workspace".to_string(), "/w".to_string()]);
    }

    #[test]
    fn settings_workspace_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ConfigDir::open(dir.path().join("cfg")).unwrap();
        let s = kaer_store::Settings { workspace: Some(dir.path().join("ws")), ..Default::default() };
        cfg.save_settings(&s).unwrap();
        let ctx = Ctx { workspace: None, config: Some(dir.path().join("cfg")) };
        assert_eq!(ctx.workspace_root().unwrap(), dir.path().join("ws"));
    }

    #[test]
    fn extensions() {
        assert_eq!(ext_for("image/png"), "png");
        assert_eq!(ext_for("image/jpeg"), "jpg");
        assert_eq!(ext_for("application/x"), "bin");
    }
}
