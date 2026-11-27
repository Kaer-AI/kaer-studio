//! kaer-server: Kaer Studio's local HTTP server — MCP over HTTP (`/mcp`), the
//! app API (`/api/*`), the event WebSocket (`/events`), assets, paint layers,
//! workspace files and the UI. Binds 127.0.0.1 only. docs/ARCHITECTURE.md.
//!
//! The public API below is the contract the CLI (`kaer-studio serve`) and the
//! desktop shell (apps/studio/src-tauri) are written against.
//!
//! Who is calling:
//! - the `kaer_session_<port>` cookie ([`cookie_name`]) is **the person** (the
//!   app UI). It carries an in-memory session secret that is not the bearer
//!   token; the only way to get it is `GET /auth?code=…` with a one-time launch
//!   code (from [`RunningServer::launch_code`] / [`RunningServer::auth_url`];
//!   the older parameter name `token=` works for the code too). A process
//!   attaching to a server it did not start (the desktop app, `kaer-studio
//!   open`) trades the server's launch key for a code at `POST /auth/code`
//!   ([`sign_in_code`]); the key is reusable while the server runs and lives in
//!   the per-user config dir ([`launch_key_file`]), never in the workspace or a
//!   URL. The bearer token is refused at both. The desktop shell loads its
//!   window at `/auth` so the UI is same-origin and carries the cookie;
//! - `Authorization: Bearer <token>` (or `?token=` on media GETs) is a script or
//!   agent: `/api/call` runs as a `Cli` caller named by `X-Kaer-Agent` (default
//!   "CLI"), `/mcp` sessions are agents. Never the person, so person-only tool
//!   actions and routes stay out of reach of agents holding the token.

mod api;
mod auth;
mod events_ws;
mod httpdate;
mod live;
mod mcp_route;
mod media;
mod reply;
mod state;
mod ui;

use axum::extract::Request;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{any, get, post};
use axum::Router;
use kaer_core::{KaerError, Result};
use kaer_engine::Engine;
use state::Shared;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub use auth::cookie_name;
pub use live::{
    exchange_launch_key, find_live, launch_key_file, pid_alive, read_launch_key, sign_in_code, LiveServer, TakeoverLock, LAUNCH_KEY_HEADER, TAKEOVER_LOCK,
};
pub use ui::UI_ENV;

/// Default port when settings have none.
pub const DEFAULT_PORT: u16 = 4777;
/// Ports tried after a busy preferred port, before any free port.
const PORT_ATTEMPTS: u16 = 20;
/// How long in-flight requests may finish after shutdown starts.
const DRAIN: Duration = Duration::from_secs(5);
/// Background sweep interval (idle script sessions; MCP sessions every 4th tick).
const SWEEP_EVERY: Duration = Duration::from_secs(15);
/// Sweeper ticks between MCP session sweeps.
const MCP_SWEEP_TICKS: u8 = 4;

/// How to run the server.
#[derive(Clone, Debug, Default)]
pub struct ServeOptions {
    /// Port to bind. `None` = `settings.server.port` (default 4777); when that
    /// port is busy the next 20 ports are tried, then any free port.
    /// `Some(0)` = any free port.
    pub port: Option<u16>,
    /// Serve the UI from this directory (overrides the embedded UI and
    /// `KAER_STUDIO_UI`).
    pub ui_dir: Option<PathBuf>,
    /// Write `<workspace>/.kaer/server.json` (0600; it carries the bearer token
    /// for agents) and the person's launch-key file in the per-user config dir
    /// (`<config>/launch/<id>.json`, 0600) while running, so other processes
    /// find this server and the person can sign in to it (default for the app,
    /// `kaer-studio serve` and `kaer-studio mcp`; tests turn it off).
    pub write_server_file: bool,
}

/// A running server. Dropping it does not stop it: call [`RunningServer::shutdown`].
pub struct RunningServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    stop: CancellationToken,
    finished: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl RunningServer {
    /// The bound address (always 127.0.0.1).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The bound port.
    pub fn port(&self) -> u16 {
        self.addr().port()
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    /// `http://127.0.0.1:<port>/mcp`.
    pub fn mcp_url(&self) -> String {
        format!("{}/mcp", self.url())
    }

    /// `http://127.0.0.1:<port>/auth?code=<launch code>&next=/` — open this in
    /// the app window or a browser: it sets the person's cookie and lands on the
    /// UI. Each call mints a fresh one-time code (valid 24 h or until used, at
    /// most 32 outstanding); never hand it to an agent.
    pub fn auth_url(&self) -> String {
        format!("{}/auth?code={}&next=/", self.url(), self.launch_code().unwrap_or_default())
    }

    /// A fresh one-time launch code for `/auth?code=…` (see [`RunningServer::auth_url`]):
    /// mint one per window load. `None` only when the OS has no randomness.
    /// Regenerating the token drops outstanding codes.
    pub fn launch_code(&self) -> Option<String> {
        self.shared.mint_launch_code()
    }

    /// The current bearer token for scripts and agents (changes when the
    /// person regenerates it). It does not make a caller the person.
    pub fn token(&self) -> String {
        self.shared.token()
    }

    /// True until the server has fully stopped.
    pub fn is_running(&self) -> bool {
        !self.finished.is_cancelled()
    }

    /// Start a graceful shutdown without waiting for it (see [`RunningServer::wait`]).
    pub fn stop(&self) {
        self.stop.cancel();
    }

    /// Graceful shutdown: stop accepting, close WebSockets and MCP sessions,
    /// remove `server.json` and the launch-key file. In-flight requests get a
    /// few seconds to finish.
    pub async fn shutdown(self) {
        self.stop.cancel();
        if let Err(e) = self.task.await {
            tracing::warn!(error = %e, "server task ended abnormally");
        }
    }

    /// Wait until the server stops (after [`RunningServer::shutdown`] or an
    /// engine shutdown).
    pub async fn wait(&self) {
        self.finished.cancelled().await
    }
}

/// Start the server for `engine` (whose tool handlers, sessions and events it exposes).
///
/// Does not call [`Engine::start`]: the caller starts the engine's background
/// work once. The server stops on [`RunningServer::shutdown`] or when the
/// engine shuts down.
pub async fn serve(engine: Arc<Engine>, opts: ServeOptions) -> Result<RunningServer> {
    let token = engine.token()?;
    let preferred = opts.port.unwrap_or_else(|| engine.settings().server.port);
    let listener = bind(preferred).await?;
    let addr = listener.local_addr().map_err(|e| KaerError::io(format!("could not read the bound address: {e}")))?;
    let ui = ui::UiSource::resolve(opts.ui_dir.as_deref());
    tracing::info!(%addr, ui = ?ui, "kaer-server listening");
    let stop = engine.shutdown_token().child_token();
    let shared = Arc::new(Shared::new(engine, token, addr.port(), ui, opts.write_server_file, stop.clone())?);
    if opts.write_server_file {
        shared.write_server_file()?;
    }
    let app = router(shared.clone());
    tokio::spawn(sweeper(shared.clone()));
    let finished = CancellationToken::new();
    let task = tokio::spawn(run(listener, app, shared.clone(), finished.clone()));
    Ok(RunningServer { addr, shared, stop, finished, task })
}

/// Bind 127.0.0.1: `preferred`, the next 20 ports, then any free port (`0` = any).
async fn bind(preferred: u16) -> Result<TcpListener> {
    if preferred != 0 {
        let last = preferred.saturating_add(PORT_ATTEMPTS);
        for port in preferred..=last {
            match TcpListener::bind(("127.0.0.1", port)).await {
                Ok(l) => return Ok(l),
                Err(e) => tracing::debug!(port, error = %e, "port busy"),
            }
        }
        tracing::warn!(preferred, "ports {preferred}..={last} are busy; using any free port");
    }
    TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| {
        KaerError::io(format!("could not bind 127.0.0.1: {e}")).with_hint("check that loopback networking is available")
    })
}

async fn run(listener: TcpListener, app: Router, shared: Arc<Shared>, finished: CancellationToken) {
    let stop = shared.stop.clone();
    let server = axum::serve(listener, app).with_graceful_shutdown(stop.clone().cancelled_owned());
    let drain = async {
        stop.cancelled().await;
        tokio::time::sleep(DRAIN).await;
    };
    tokio::select! {
        r = std::future::IntoFuture::into_future(server) => {
            if let Err(e) = r {
                tracing::error!(error = %e, "server stopped with an error");
            }
        }
        _ = drain => tracing::warn!("requests still running after {DRAIN:?}; closing them"),
    }
    stop.cancel();
    let s = shared.clone();
    let _ = tokio::task::spawn_blocking(move || s.cleanup()).await;
    finished.cancel();
    tracing::info!("kaer-server stopped");
}

/// End idle script sessions and sweep idle MCP sessions until shutdown.
async fn sweeper(shared: Arc<Shared>) {
    let mut tick = tokio::time::interval(SWEEP_EVERY);
    // MCP sessions are swept every fourth tick (once a minute).
    let mut until_mcp: u8 = MCP_SWEEP_TICKS;
    loop {
        tokio::select! {
            _ = shared.stop.cancelled() => break,
            _ = tick.tick() => {
                shared.sweep_cli(state::CLI_SESSION_IDLE);
                until_mcp -= 1;
                if until_mcp == 0 {
                    until_mcp = MCP_SWEEP_TICKS;
                    let ended = shared.mcp.sweep_sessions();
                    if !ended.is_empty() {
                        tracing::debug!(count = ended.len(), "ended idle MCP sessions");
                    }
                }
            }
        }
    }
}

fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/mcp", any(mcp_route::handle))
        .route("/api/call/{tool}", post(api::call))
        .route("/api/state", get(api::state))
        .route("/api/focus", get(api::get_focus).post(api::set_focus))
        .route("/api/scene", get(api::scene))
        .route("/api/frames", get(api::frames))
        .route("/api/thumb", get(media::thumb))
        .route("/api/sample", get(api::sample))
        .route("/api/activity", get(api::activity))
        .route("/api/upload", post(api::upload))
        .route("/api/reveal", post(api::reveal))
        .route("/api/settings", get(api::get_settings).post(api::patch_settings))
        .route("/api/secrets", get(api::get_secrets).post(api::set_secret))
        .route("/api/token/regenerate", post(api::regenerate_token))
        .route("/api/connect", get(api::connect))
        .route("/api/assistant/threads", get(api::assistant_threads))
        .route("/api/assistant/threads/{id}", get(api::assistant_thread).delete(api::assistant_delete))
        .route("/api/assistant/send", post(api::assistant_send))
        .route("/api/assistant/cancel", post(api::assistant_cancel))
        .route("/api/assistant/approve", post(api::assistant_approve))
        .route("/assets/{project}/{hash}", get(media::asset))
        .route("/layers/{project}/{scene}/{node}/{cel}", get(media::layer))
        .route("/files", get(media::file))
        .route("/events", get(events_ws::handle))
        .route("/auth", get(ui::login))
        .route("/auth/code", post(ui::launch_code))
        .fallback(ui::fallback)
        .method_not_allowed_fallback(reply::method_not_allowed)
        .layer(middleware::from_fn_with_state(shared.clone(), auth::guard))
        .layer(middleware::from_fn(log_request))
        .with_state(shared)
}

/// One debug line per request (path only: queries may carry the token).
async fn log_request(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = Instant::now();
    let resp = next.run(req).await;
    tracing::debug!(%method, %path, status = resp.status().as_u16(), ms = started.elapsed().as_millis() as u64, "request");
    resp
}

/// The lockfile [`find_live`] reads for a workspace: `<root>/.kaer/server.json`.
pub fn server_file(workspace_root: &Path) -> PathBuf {
    workspace_root.join(kaer_store::workspace::KAER_DIR).join(kaer_store::workspace::SERVER_FILE)
}
