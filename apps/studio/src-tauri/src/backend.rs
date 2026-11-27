//! The engine and the local server behind the window: started in-process, or
//! an already-running server for the same workspace (`kaer-studio serve`,
//! `kaer-studio mcp`, or another engine) that the window attaches to instead
//! of starting a second engine.
//!
//! An attached window signs in with a one-time launch code that this process
//! gets for every window load by trading the server's launch key (kept in the
//! per-user config dir, never in the workspace) at its `POST /auth/code`
//! ([`kaer_server::sign_in_code`]). While attached, [`watch`] looks at the
//! workspace every [`WATCH_EVERY`]; when the server's process has gone, the
//! window moves to the workspace's next live server, or this process runs the
//! engine itself when none comes up, and the window reloads signed in there.
//! [`Watch`] makes that decision without any I/O.

use crate::nav::SignIn;
use anyhow::{anyhow, bail, Context};
use kaer_engine::{Engine, EngineOptions};
use kaer_server::{LiveServer, RunningServer, ServeOptions, TakeoverLock};
use kaer_store::config::Theme;
use kaer_store::{ConfigDir, Workspace};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long exit waits for the server and the engine to stop (each).
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// How often an attached window looks at the workspace's live server.
pub const WATCH_EVERY: Duration = Duration::from_secs(2);
/// Looks in a row that find the attached server's process gone, and no other
/// live server, before this process runs the engine: a restarting
/// `kaer-studio serve` gets that long to come back.
pub const LOST_AFTER: u32 = 2;
/// Sign-in attempts at one new server before the window stops trying it (an
/// older version, or one using another config dir).
pub const ATTACH_TRIES: u32 = 3;

/// What the shell needs from settings before the engine opens.
#[derive(Clone, Debug, Default)]
pub struct Prefs {
    /// `settings.theme`.
    pub theme: Theme,
    /// The workspace the engine will open (settings `workspace`, else
    /// `$KAER_STUDIO_HOME`, else `~/Kaer Studio`), when it can be resolved.
    pub workspace: Option<PathBuf>,
}

impl Prefs {
    /// Read `settings.json` from the config dir. Never fails: unreadable
    /// settings give the defaults (the engine reports real problems on open).
    pub fn load() -> Prefs {
        let settings = ConfigDir::open_default().and_then(|c| c.load_settings());
        let settings = match settings {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = %e, "settings unreadable; using defaults");
                return Prefs { theme: Theme::default(), workspace: Workspace::default_root().ok() };
            }
        };
        let workspace = settings.workspace.clone().or_else(|| Workspace::default_root().ok());
        Prefs { theme: settings.theme, workspace }
    }
}

// ───────────────────────────── the watch ─────────────────────────────

/// Which server a window is on: what changes in `server.json` when another
/// server takes the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerId {
    /// Server process id.
    pub pid: u32,
    /// Port on 127.0.0.1.
    pub port: u16,
    /// Start time, Unix ms.
    pub started_ms: i64,
}

impl ServerId {
    /// The id of `live`.
    pub fn of(live: &LiveServer) -> ServerId {
        ServerId { pid: live.info.pid, port: live.info.port, started_ms: live.info.started_ms }
    }
}

/// What one look at the workspace found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// This live server runs the workspace.
    Live(ServerId),
    /// No live server, but the attached server's process still runs (busy,
    /// hung or shutting down): never start a second engine next to it.
    Quiet,
    /// No live server, and the attached server's process has exited.
    Gone,
}

/// What an attached window does after a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing: its server is still there, or only just went away.
    Stay,
    /// Another live server runs the workspace now: sign the window in there.
    Attach(ServerId),
    /// The attached server is gone and none took its place: run the engine in
    /// this process (unless another process is already taking over).
    Own,
}

/// An attached window's watch: what to do after each look. No I/O
/// ([`Backend::look`] does the looking).
#[derive(Debug, Default)]
pub struct Watch {
    /// Looks in a row that found the attached server gone.
    gone: u32,
    /// A server the window could not sign in to, and how many times.
    refused: Option<(ServerId, u32)>,
}

impl Watch {
    /// The window is on `on`, and a look found `seen`.
    pub fn look(&mut self, on: ServerId, seen: Seen) -> Step {
        match seen {
            Seen::Live(id) => {
                self.gone = 0;
                let given_up = matches!(self.refused, Some((r, tries)) if r == id && tries >= ATTACH_TRIES);
                if id == on || given_up {
                    Step::Stay
                } else {
                    Step::Attach(id)
                }
            }
            Seen::Quiet => {
                self.gone = 0;
                Step::Stay
            }
            Seen::Gone => {
                self.gone += 1;
                if self.gone < LOST_AFTER {
                    return Step::Stay;
                }
                self.gone = 0;
                Step::Own
            }
        }
    }

    /// Signing the window in at `id` failed.
    pub fn refused(&mut self, id: ServerId) {
        let tries = match self.refused {
            Some((r, n)) if r == id => n + 1,
            _ => 1,
        };
        self.refused = Some((id, tries));
    }
}

// ───────────────────────────── the backend ─────────────────────────────

/// The server the window talks to.
pub struct Backend {
    /// The workspace, where live servers for it are found (when it resolved).
    root: Option<PathBuf>,
    /// The per-user config dir, where an attached server keeps the launch key.
    config: Option<PathBuf>,
    /// How this process opens and serves an engine of its own.
    engine: EngineOptions,
    serve: ServeOptions,
    state: Mutex<State>,
}

enum State {
    /// This process runs the engine and the server.
    Owned(Owned),
    /// Another process's live server.
    Attached(LiveServer),
    /// Shut down (the app is quitting).
    Stopped,
}

struct Owned {
    engine: Arc<Engine>,
    server: RunningServer,
}

impl Backend {
    /// Attach to a live server for the workspace, or open the engine, start
    /// its background work and serve it. Blocks on the Tauri async runtime;
    /// call from the main thread (setup), not from async code.
    pub fn start(prefs: &Prefs) -> anyhow::Result<Backend> {
        let config = ConfigDir::default_path().ok();
        let engine = EngineOptions::default();
        let serve = ServeOptions { port: None, ui_dir: None, write_server_file: true };
        if let Some(root) = &prefs.workspace {
            if let Some(live) = tauri::async_runtime::block_on(kaer_server::find_live(root)) {
                let info = &live.info;
                tracing::info!(port = info.port, pid = info.pid, version = %info.version, "attaching to the running Kaer Studio server");
                return Ok(Backend::new(Some(root.clone()), config, engine, serve, State::Attached(live)));
            }
        }
        let owned = tauri::async_runtime::block_on(run_engine(&engine, &serve))?;
        let root = Some(owned.engine.workspace().root().to_path_buf());
        Ok(Backend::new(root, config, engine, serve, State::Owned(owned)))
    }

    fn new(root: Option<PathBuf>, config: Option<PathBuf>, engine: EngineOptions, serve: ServeOptions, state: State) -> Backend {
        Backend { root, config, engine, serve, state: Mutex::new(state) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The server's port on 127.0.0.1 (`None` once shut down).
    pub fn port(&self) -> Option<u16> {
        match &*self.lock() {
            State::Owned(owned) => Some(owned.server.port()),
            State::Attached(live) => Some(live.info.port),
            State::Stopped => None,
        }
    }

    /// True while this process runs the engine.
    pub fn owned(&self) -> bool {
        matches!(&*self.lock(), State::Owned(_))
    }

    fn attached(&self) -> Option<LiveServer> {
        match &*self.lock() {
            State::Attached(live) => Some(live.clone()),
            _ => None,
        }
    }

    /// The port to load and a fresh one-time launch code for it: mint one per
    /// window load. From the server this process runs, or traded for the
    /// attached server's launch key (so the key never goes in a URL).
    pub async fn sign_in(&self) -> anyhow::Result<(u16, SignIn)> {
        let live = match &*self.lock() {
            State::Owned(owned) => {
                let code = owned.server.launch_code().ok_or_else(|| anyhow!("The local Kaer Studio server could not create a sign-in for this window"))?;
                return Ok((owned.server.port(), SignIn::code(code)));
            }
            State::Attached(live) => live.clone(),
            State::Stopped => bail!("Kaer Studio has shut down"),
        };
        let code = self.code_at(&live).await?;
        Ok((live.info.port, SignIn::code(code)))
    }

    /// A launch code from `live`, another process's server, for its launch key.
    async fn code_at(&self, live: &LiveServer) -> anyhow::Result<String> {
        let (pid, port) = (live.info.pid, live.info.port);
        let (Some(root), Some(config)) = (&self.root, &self.config) else {
            bail!("Kaer Studio is already running for this workspace (process {pid}, port {port}), but this window cannot find its sign-in key: the config folder is unknown.");
        };
        kaer_server::sign_in_code(config, root, live).await.map_err(|e| {
            anyhow!(
                "Kaer Studio is already running for this workspace (process {pid}, port {port}), and this window cannot sign in to it: {}. Quit it, then open the app again.",
                e.to_line()
            )
        })
    }

    /// One look at the workspace while the window is attached ([`Watch`]
    /// decides): when the attached server's process has gone, move to the
    /// workspace's next live server, or run the engine in this process when
    /// none came up. Returns the port and a sign-in to reload the window with
    /// after a move; `None` when nothing changed (or the move failed: logged).
    pub async fn look(&self, watch: &mut Watch) -> Option<(u16, SignIn)> {
        let on = self.attached()?;
        let root = self.root.clone()?;
        let found = kaer_server::find_live(&root).await;
        let seen = match &found {
            Some(live) => Seen::Live(ServerId::of(live)),
            None => {
                let pid = on.info.pid;
                let alive = tauri::async_runtime::spawn_blocking(move || kaer_server::pid_alive(pid)).await.unwrap_or(true);
                if alive {
                    Seen::Quiet
                } else {
                    Seen::Gone
                }
            }
        };
        match watch.look(ServerId::of(&on), seen) {
            Step::Stay => None,
            Step::Attach(_) => self.move_to(found?, watch).await,
            Step::Own => self.take_over(&root, watch).await,
        }
    }

    /// Sign the window in at `live`, the workspace's new server.
    async fn move_to(&self, live: LiveServer, watch: &mut Watch) -> Option<(u16, SignIn)> {
        let id = ServerId::of(&live);
        match self.code_at(&live).await {
            Ok(code) => {
                self.replace(State::Attached(live)).ok()?;
                tracing::info!(port = id.port, pid = id.pid, "the window moved to the workspace's new Kaer Studio server");
                Some((id.port, SignIn::code(code)))
            }
            Err(e) => {
                tracing::warn!(port = id.port, pid = id.pid, error = %format!("{e:#}"), "could not sign the window in to the workspace's new Kaer Studio server");
                watch.refused(id);
                None
            }
        }
    }

    /// The attached server has gone: run the engine here, unless another
    /// process is taking over the workspace (the window joins its server on a
    /// later look) or just did.
    async fn take_over(&self, root: &Path, watch: &mut Watch) -> Option<(u16, SignIn)> {
        let Some(lock) = TakeoverLock::acquire(root) else {
            tracing::info!("another process is taking over the workspace; waiting for its server");
            return None;
        };
        if let Some(live) = kaer_server::find_live(root).await {
            drop(lock);
            return self.move_to(live, watch).await;
        }
        tracing::warn!("the Kaer Studio server this window used has stopped; running the engine in this process");
        let owned = match run_engine(&self.engine, &self.serve).await {
            Ok(owned) => owned,
            Err(e) => {
                tracing::error!(error = %format!("{e:#}"), "could not run the engine after the Kaer Studio server this window used stopped");
                return None;
            }
        };
        // server.json is written: other processes now find this server.
        drop(lock);
        let (port, code) = (owned.server.port(), owned.server.launch_code());
        if let Err(State::Owned(late)) = self.replace(State::Owned(owned)) {
            // The app quit meanwhile.
            stop_owned(late).await;
            return None;
        }
        Some((port, SignIn::code(code?)))
    }

    /// Switch to `next`; hands it back once shut down.
    fn replace(&self, next: State) -> Result<(), State> {
        let mut state = self.lock();
        if matches!(*state, State::Stopped) {
            return Err(next);
        }
        *state = next;
        Ok(())
    }

    /// Stop the server (removes `server.json` and the launch-key file) and
    /// the engine, each bounded by [`SHUTDOWN_TIMEOUT`], and end the watch.
    /// Idempotent; when attached it only ends the watch. Blocks: call from
    /// the main thread / event loop.
    pub fn shutdown(&self) {
        let State::Owned(owned) = std::mem::replace(&mut *self.lock(), State::Stopped) else { return };
        tracing::info!("shutting down");
        tauri::async_runtime::block_on(stop_owned(owned));
    }
}

/// While the window is attached to another process's server, look at the
/// workspace every [`WATCH_EVERY`] ([`Backend::look`]) and hand `reload` the
/// port and sign-in after each move. Ends once this process runs the engine,
/// or at shutdown.
pub fn watch(backend: Arc<Backend>, reload: impl Fn(u16, SignIn) + Send + 'static) {
    if backend.attached().is_none() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut watch = Watch::default();
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            if backend.attached().is_none() {
                break;
            }
            if let Some((port, sign_in)) = backend.look(&mut watch).await {
                reload(port, sign_in);
            }
        }
    });
}

/// Open the engine, start its background work and serve it.
async fn run_engine(opts: &EngineOptions, serve: &ServeOptions) -> anyhow::Result<Owned> {
    let opts = opts.clone();
    let opened = tauri::async_runtime::spawn_blocking(move || Engine::open(opts)).await.map_err(|e| anyhow!("{e}"))?;
    let engine = opened.map_err(|e| anyhow!("{}", describe(&e))).context("Could not open the Kaer Studio workspace")?;
    tracing::info!(workspace = %engine.workspace().root().display(), version = engine.version(), "engine open");
    {
        let engine = engine.clone();
        tauri::async_runtime::spawn(async move { engine.start().await });
    }
    match kaer_server::serve(engine.clone(), serve.clone()).await {
        Ok(server) => {
            tracing::info!(url = %server.url(), "server listening");
            Ok(Owned { engine, server })
        }
        Err(e) => {
            stop_engine(&engine).await;
            Err(anyhow!("{}", describe(&e)).context("Could not start the local Kaer Studio server"))
        }
    }
}

async fn stop_owned(Owned { engine, server }: Owned) {
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, server.shutdown()).await.is_err() {
        tracing::warn!("server shutdown timed out");
    }
    stop_engine(&engine).await;
}

async fn stop_engine(engine: &Arc<Engine>) {
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, engine.shutdown()).await.is_err() {
        tracing::warn!("engine shutdown timed out");
    }
}

/// An engine error as one readable message (message, then the hint).
fn describe(e: &kaer_core::KaerError) -> String {
    match &e.hint {
        Some(hint) if !hint.is_empty() => format!("{} ({hint})", e.message),
        _ => e.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_store::ServerInfo;
    use std::io::{Read, Write};
    use tauri::async_runtime::block_on;

    fn id(pid: u32, port: u16) -> ServerId {
        ServerId { pid, port, started_ms: 1 }
    }

    #[test]
    fn a_window_stays_while_its_server_answers_or_its_process_still_runs() {
        let on = id(42, 4790);
        let mut w = Watch::default();
        for _ in 0..10 {
            assert_eq!(w.look(on, Seen::Live(on)), Step::Stay);
            // Busy, hung or shutting down: never a second engine next to it.
            assert_eq!(w.look(on, Seen::Quiet), Step::Stay);
        }
    }

    #[test]
    fn a_gone_server_is_replaced_by_an_engine_here_after_two_looks_in_a_row() {
        let on = id(42, 4790);
        let mut w = Watch::default();
        assert_eq!(w.look(on, Seen::Gone), Step::Stay, "a restarting server gets a moment");
        assert_eq!(w.look(on, Seen::Gone), Step::Own);
        // Not in a row: the count starts again.
        assert_eq!(w.look(on, Seen::Gone), Step::Stay);
        assert_eq!(w.look(on, Seen::Quiet), Step::Stay);
        assert_eq!(w.look(on, Seen::Gone), Step::Stay);
        assert_eq!(w.look(on, Seen::Live(on)), Step::Stay);
        assert_eq!(w.look(on, Seen::Gone), Step::Stay);
        // A failed takeover is tried again after two more looks.
        assert_eq!(w.look(on, Seen::Gone), Step::Own);
    }

    #[test]
    fn a_new_live_server_is_joined_and_one_that_refuses_is_given_up_after_three_tries() {
        let (on, next, other) = (id(42, 4790), id(43, 4791), id(44, 4777));
        let mut w = Watch::default();
        assert_eq!(w.look(on, Seen::Gone), Step::Stay);
        assert_eq!(w.look(on, Seen::Live(next)), Step::Attach(next), "a new server comes before an engine here");
        for _ in 1..ATTACH_TRIES {
            w.refused(next);
            assert_eq!(w.look(on, Seen::Live(next)), Step::Attach(next), "tried again");
        }
        w.refused(next);
        assert_eq!(w.look(on, Seen::Live(next)), Step::Stay, "given up after {ATTACH_TRIES} tries");
        assert_eq!(w.look(on, Seen::Live(other)), Step::Attach(other), "another server is tried afresh");
        // The same server under a new start time is a new server.
        let restarted = ServerId { started_ms: 2, ..next };
        assert_eq!(w.look(on, Seen::Live(restarted)), Step::Attach(restarted));
    }

    /// A fresh folder under the system temp dir, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("kaer-app-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The pid of a process that has exited.
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    fn server(pid: u32, port: u16) -> LiveServer {
        LiveServer { info: ServerInfo { pid, port, token: "bearer".into(), version: "0.1.0".into(), started_ms: 1 } }
    }

    /// A backend attached to `on`, for the isolated engine in `dir`.
    fn attached(dir: &Path, on: LiveServer) -> Backend {
        let engine = EngineOptions::isolated(dir);
        let serve = ServeOptions { port: Some(0), ui_dir: None, write_server_file: true };
        Backend::new(engine.workspace.clone(), engine.config.clone(), engine, serve, State::Attached(on))
    }

    /// `GET path` on the local server at `port`: the raw response.
    fn get(port: u16, path: &str) -> String {
        let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(conn, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        conn.read_to_string(&mut out).unwrap();
        out
    }

    /// `code` signs the person in once at the server on `port`.
    fn assert_signs_in_once(port: u16, sign_in: &SignIn) {
        let path = format!("/auth?code={}&next=/", sign_in.param().1);
        let first = get(port, &path);
        assert!(first.starts_with("HTTP/1.1 302"), "{first}");
        assert!(first.to_ascii_lowercase().contains(&format!("set-cookie: {}=", kaer_server::cookie_name(port))), "{first}");
        assert!(get(port, &path).starts_with("HTTP/1.1 401"), "a launch code works once");
    }

    #[test]
    fn an_attached_window_that_cannot_sign_in_names_the_process_not_the_token() {
        let dir = Scratch::new("no-key");
        let backend = attached(&dir.0, server(42, 4790));
        assert_eq!((backend.port(), backend.owned()), (Some(4790), false));
        let Err(e) = block_on(backend.sign_in()) else { panic!("signed in without a launch key") };
        let message = format!("{e:#}");
        assert!(message.contains("process 42") && message.contains("port 4790"), "{message}");
        assert!(message.contains("older version"), "says why: {message}");
        assert!(!message.contains("bearer"), "{message}");
    }

    #[test]
    fn a_stopped_backend_has_no_sign_in_and_no_watch() {
        let dir = Scratch::new("stopped");
        let backend = attached(&dir.0, server(42, 4790));
        backend.shutdown();
        assert_eq!(backend.port(), None);
        assert!(block_on(backend.sign_in()).is_err());
        assert!(block_on(backend.look(&mut Watch::default())).is_none());
        backend.shutdown();
    }

    #[test]
    fn a_window_whose_server_exited_runs_the_engine_here_signed_in() {
        let dir = Scratch::new("own");
        let backend = attached(&dir.0, server(dead_pid(), 9));
        let root = backend.root.clone().unwrap();
        let mut watch = Watch::default();
        assert!(block_on(backend.look(&mut watch)).is_none(), "one look is not enough");
        let (port, sign_in) = block_on(backend.look(&mut watch)).expect("the window reloads on an engine here");
        assert!(backend.owned());
        assert_eq!(backend.port(), Some(port));
        assert_ne!(port, 9);
        assert!(!root.join(".kaer").join(kaer_server::TAKEOVER_LOCK).exists(), "the takeover lock is released");
        let live = block_on(kaer_server::find_live(&root)).expect("other processes find this server");
        assert_eq!(live.info.port, port);
        assert_signs_in_once(port, &sign_in);
        // A fresh code for every window load.
        let (again, sign_in) = block_on(backend.sign_in()).unwrap();
        assert_eq!(again, port);
        assert_signs_in_once(port, &sign_in);
        assert!(block_on(backend.look(&mut watch)).is_none(), "an owned backend is not watched");
        backend.shutdown();
        assert!(block_on(kaer_server::find_live(&root)).is_none(), "server.json is removed on exit");
    }

    #[test]
    fn a_window_whose_server_exited_moves_to_the_workspaces_new_server() {
        let dir = Scratch::new("move");
        let backend = attached(&dir.0, server(dead_pid(), 9));
        let root = backend.root.clone().unwrap();
        // Another process (here: this one) took the workspace over meanwhile.
        let next = block_on(run_engine(&backend.engine, &backend.serve)).unwrap();
        let next_port = next.server.port();
        let (port, sign_in) = block_on(backend.look(&mut Watch::default())).expect("the window reloads on the new server");
        assert_eq!(port, next_port);
        assert_eq!((backend.port(), backend.owned()), (Some(next_port), false));
        assert_signs_in_once(port, &sign_in);
        // Attached: a fresh code for every window load, traded for the key.
        let (again, sign_in) = block_on(backend.sign_in()).unwrap();
        assert_eq!(again, next_port);
        assert_signs_in_once(port, &sign_in);
        assert!(block_on(backend.look(&mut Watch::default())).is_none(), "stays on a server that answers");
        backend.shutdown();
        block_on(stop_owned(next));
        assert!(block_on(kaer_server::find_live(&root)).is_none());
    }
}
