//! Server-wide state shared by every request: the engine, the MCP server, the
//! bearer token, the person's session secret, launch key and launch codes,
//! script-caller sessions, the `server.json` lockfile and the launch-key file.
//!
//! The bearer token (config dir, `server.json`, `/api/connect`) is what agents
//! and scripts hold. The person's credential is separate: an in-memory session
//! secret carried by the `kaer_session_<port>` cookie, obtained only at `/auth`
//! with a one-time launch code ([`Shared::mint_launch_code`]: printed links,
//! the app's own window, and `POST /auth/code` for a caller holding the launch
//! key). The launch key ([`Shared::launch_key`]) lives in the per-user config
//! dir (`<config>/launch/<id>.json`), never in the workspace, for the app and
//! `kaer-studio open` when they attach to a server another process runs.
//! Holding the bearer token therefore never makes a caller the person.

use crate::live::{self, LaunchRecord, LiveServer};
use crate::ui::UiSource;
use kaer_core::model::now_ms;
use kaer_core::Result;
use kaer_engine::{Caller, CallerKind, Engine, SessionState};
use kaer_mcp::McpServer;
use kaer_store::config::random_token;
use kaer_store::ServerInfo;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// A script caller (`kaer-studio call`, curl) ends after this long without calls.
pub(crate) const CLI_SESSION_IDLE: Duration = Duration::from_secs(60);

/// How long an unused launch code stays redeemable.
pub(crate) const LAUNCH_CODE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Most outstanding launch codes (the oldest are dropped first).
const MAX_LAUNCH_CODES: usize = 32;

/// One engine session per script-caller name.
struct CliSession {
    caller: Caller,
    /// When the last call started or finished.
    last: Instant,
    /// Calls still running (a busy session is never idle).
    busy: usize,
}

/// One in-flight script call: keeps its session from being swept; dropping it
/// marks the call finished. From [`Shared::cli_begin`].
pub(crate) struct CliCall {
    shared: Arc<Shared>,
    name: String,
    /// The caller to run the call as.
    pub caller: Caller,
}

impl Drop for CliCall {
    fn drop(&mut self) {
        let mut map = self.shared.cli.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get_mut(&self.name) {
            if s.caller.session == self.caller.session {
                s.busy = s.busy.saturating_sub(1);
                s.last = Instant::now();
            }
        }
    }
}

/// Everything a request handler needs.
pub(crate) struct Shared {
    /// The engine.
    pub engine: Arc<Engine>,
    /// One MCP server for the whole process (`/mcp`).
    pub mcp: Arc<McpServer>,
    /// Bound port.
    pub port: u16,
    /// Where the UI comes from.
    pub ui: UiSource,
    /// Fires on server (or engine) shutdown.
    pub stop: CancellationToken,
    token: RwLock<String>,
    /// The person's cookie value (never written anywhere; rotated with the token).
    session: RwLock<String>,
    /// The person's reusable sign-in key, traded at `POST /auth/code` for
    /// launch codes (in the per-user config dir; new per server process,
    /// rotated with the token).
    launch_key: RwLock<String>,
    /// Unredeemed one-time launch codes for `/auth`, oldest first.
    launch_codes: Mutex<Vec<(String, Instant)>>,
    /// Held while the token is regenerated: one regeneration at a time.
    regen: Mutex<()>,
    write_server_file: bool,
    started_ms: i64,
    cli: Mutex<HashMap<String, CliSession>>,
}

impl Shared {
    /// New state for a server bound to `port`.
    pub(crate) fn new(
        engine: Arc<Engine>,
        token: String,
        port: u16,
        ui: UiSource,
        write_server_file: bool,
        stop: CancellationToken,
    ) -> Result<Shared> {
        let mcp = engine.mcp_server();
        Ok(Shared {
            engine,
            mcp,
            port,
            ui,
            stop,
            token: RwLock::new(token),
            session: RwLock::new(random_token()?),
            launch_key: RwLock::new(random_token()?),
            launch_codes: Mutex::new(Vec::new()),
            regen: Mutex::new(()),
            write_server_file,
            started_ms: now_ms(),
            cli: Mutex::new(HashMap::new()),
        })
    }

    /// The current bearer token.
    pub(crate) fn token(&self) -> String {
        self.token.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Constant-time check of a presented token.
    pub(crate) fn token_matches(&self, candidate: &str) -> bool {
        let token = self.token.read().unwrap_or_else(|e| e.into_inner());
        constant_time_eq(token.as_bytes(), candidate.trim().as_bytes())
    }

    /// The person's current session secret (the `kaer_session_<port>` cookie value).
    pub(crate) fn session_secret(&self) -> String {
        self.session.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Constant-time check of a presented session cookie.
    pub(crate) fn session_matches(&self, candidate: &str) -> bool {
        let session = self.session.read().unwrap_or_else(|e| e.into_inner());
        constant_time_eq(session.as_bytes(), candidate.trim().as_bytes())
    }

    /// The person's current launch key (for `POST /auth/code`; written to the
    /// per-user config dir).
    pub(crate) fn launch_key(&self) -> String {
        self.launch_key.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Constant-time check of a presented launch key (reusable, unlike a code).
    pub(crate) fn launch_key_matches(&self, candidate: &str) -> bool {
        let key = self.launch_key.read().unwrap_or_else(|e| e.into_inner());
        constant_time_eq(key.as_bytes(), candidate.trim().as_bytes())
    }

    /// A fresh one-time launch code for `/auth?code=…` (valid for
    /// [`LAUNCH_CODE_TTL`] or until redeemed). `None` without OS randomness.
    pub(crate) fn mint_launch_code(&self) -> Option<String> {
        let code = match random_token() {
            Ok(c) => c,
            Err(e) => {
                tracing::error!(error = %e, "could not mint a launch code");
                return None;
            }
        };
        let mut codes = self.launch_codes.lock().unwrap_or_else(|e| e.into_inner());
        codes.retain(|(_, at)| at.elapsed() < LAUNCH_CODE_TTL);
        if codes.len() >= MAX_LAUNCH_CODES {
            let excess = codes.len() + 1 - MAX_LAUNCH_CODES;
            codes.drain(..excess);
        }
        codes.push((code.clone(), Instant::now()));
        Some(code)
    }

    /// Redeem a launch code: true (and the code is gone) when it was valid.
    /// Every outstanding code is compared in constant time.
    pub(crate) fn redeem_launch_code(&self, candidate: &str) -> bool {
        let candidate = candidate.trim().as_bytes();
        let mut codes = self.launch_codes.lock().unwrap_or_else(|e| e.into_inner());
        codes.retain(|(_, at)| at.elapsed() < LAUNCH_CODE_TTL);
        let mut hit = None;
        for (i, (code, _)) in codes.iter().enumerate() {
            if constant_time_eq(code.as_bytes(), candidate) {
                hit = Some(i);
            }
        }
        match hit {
            Some(i) => {
                codes.remove(i);
                true
            }
            None => false,
        }
    }

    /// Make a new token, a new person session secret and a new launch key;
    /// outstanding launch codes are dropped. Old tokens, cookies, keys and
    /// sign-in links stop working.
    ///
    /// Everything is persisted first (the config dir's token, then the
    /// launch-key file and `server.json`, each written atomically) and only
    /// then swapped in memory. When a write fails, the old token and key are
    /// put back on disk and stay live, so every copy keeps agreeing. One
    /// regeneration runs at a time, so concurrent requests (a double click)
    /// cannot interleave their writes and swaps either.
    pub(crate) fn regenerate_token(&self) -> Result<String> {
        let _one_at_a_time = self.regen.lock().unwrap_or_else(|e| e.into_inner());
        let session = random_token()?;
        let key = random_token()?;
        let (old_token, old_key) = (self.token(), self.launch_key());
        let fresh = self.engine.regenerate_token()?;
        let persisted = if self.write_server_file { self.write_files(&fresh, &key) } else { Ok(()) };
        if let Err(e) = persisted {
            let config = self.engine.config().path();
            let restored = live::restore_token(config, &old_token).and_then(|()| live::write_launch_record(config, &self.launch_record(&old_key)));
            if let Err(e2) = restored {
                tracing::warn!(error = %e2, "could not put the old token back after a failed regenerate");
            }
            return Err(e);
        }
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = fresh.clone();
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = session;
        *self.launch_key.write().unwrap_or_else(|e| e.into_inner()) = key;
        self.launch_codes.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(fresh)
    }

    /// `http://127.0.0.1:<port>`.
    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The lockfile contents for this server with `token`.
    fn server_file_contents(&self, token: &str) -> LiveServer {
        let info = ServerInfo {
            pid: std::process::id(),
            port: self.port,
            token: token.to_string(),
            version: self.engine.version().to_string(),
            started_ms: self.started_ms,
        };
        LiveServer { info }
    }

    /// The launch-key file contents for this server with `key`.
    fn launch_record(&self, key: &str) -> LaunchRecord {
        LaunchRecord {
            workspace: live::canonical(self.engine.workspace().root()),
            pid: std::process::id(),
            port: self.port,
            started_ms: self.started_ms,
            key: key.to_string(),
        }
    }

    /// Write the launch-key file (per-user config dir), then `server.json`
    /// (workspace), for `token` and `key`; each atomically and owner-only.
    fn write_files(&self, token: &str, key: &str) -> Result<()> {
        live::write_launch_record(self.engine.config().path(), &self.launch_record(key))?;
        live::write_server_file(&self.engine.workspace().server_file(), &self.server_file_contents(token))
    }

    /// Write `<workspace>/.kaer/server.json` (0600: it holds the bearer token)
    /// and `<config>/launch/<id>.json` (0600: the person's launch key).
    pub(crate) fn write_server_file(&self) -> Result<()> {
        self.write_files(&self.token(), &self.launch_key())
    }

    /// Remove `server.json` and the launch-key file when they are still ours
    /// (another server may have replaced them).
    fn remove_server_file(&self) {
        if !self.write_server_file {
            return;
        }
        live::remove_launch_record(self.engine.config().path(), self.engine.workspace().root(), std::process::id(), self.port);
        let ws = self.engine.workspace();
        match ws.read_server_info() {
            Ok(Some(info)) if info.pid == std::process::id() && info.port == self.port => {
                if let Err(e) = ws.remove_server_info() {
                    tracing::warn!(error = %e, "could not remove server.json");
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not read server.json"),
        }
    }

    /// Start a call by the script caller named `name`: its engine session
    /// (created on first use) is marked busy until the returned guard drops.
    pub(crate) fn cli_begin(self: &Arc<Self>, name: &str) -> CliCall {
        let mut map = self.cli.lock().unwrap_or_else(|e| e.into_inner());
        let live = map.get(name).is_some_and(|s| self.session_live(&s.caller.session));
        if !live {
            let caller = self.engine.open_session(name, CallerKind::Cli, None);
            map.insert(name.to_string(), CliSession { caller, last: Instant::now(), busy: 0 });
        }
        let caller = match map.get_mut(name) {
            Some(s) => {
                s.busy += 1;
                s.last = Instant::now();
                s.caller.clone()
            }
            // Unreachable (inserted above); fall back to an untracked session.
            None => self.engine.open_session(name, CallerKind::Cli, None),
        };
        drop(map);
        CliCall { shared: self.clone(), name: name.to_string(), caller }
    }

    /// True while the engine still lists the session as present (not left).
    fn session_live(&self, id: &str) -> bool {
        self.engine.sessions().get(id).is_some_and(|s| s.state != SessionState::Left)
    }

    /// End script-caller sessions with no call running and none for longer than `idle`.
    pub(crate) fn sweep_cli(&self, idle: Duration) {
        self.end_cli_where(|s| s.busy == 0 && s.last.elapsed() > idle);
    }

    /// End every script-caller session (shutdown).
    fn end_all_cli(&self) {
        self.end_cli_where(|_| true);
    }

    fn end_cli_where(&self, pick: impl Fn(&CliSession) -> bool) {
        let ended: Vec<Caller> = {
            let mut map = self.cli.lock().unwrap_or_else(|e| e.into_inner());
            let mut names: Vec<String> = map.iter().filter(|(_, s)| pick(s)).map(|(k, _)| k.clone()).collect();
            names.sort();
            names.iter().filter_map(|n| map.remove(n)).map(|s| s.caller).collect()
        };
        for c in ended {
            self.engine.end_session(&c.session);
        }
    }

    /// End every MCP and script session and remove `server.json` (shutdown).
    pub(crate) fn cleanup(&self) {
        for info in self.mcp.sessions().list() {
            if let Some(session) = self.mcp.sessions().remove(&info.id) {
                self.mcp.handler().on_session_end(&session.info());
            }
        }
        self.end_all_cli();
        self.remove_server_file();
    }
}

/// Compare two byte strings without an early exit on the first difference.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    // Keep the comparison from being optimised into an early exit.
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(dir: &std::path::Path) -> Arc<Shared> {
        shared_with(dir, false)
    }

    /// With `server.json` and the launch-key file on (no listener needed).
    fn shared_with(dir: &std::path::Path, files: bool) -> Arc<Shared> {
        let engine = Engine::open(kaer_engine::EngineOptions::isolated(dir)).expect("engine");
        let token = engine.token().expect("token");
        Arc::new(Shared::new(engine, token, 4999, UiSource::Fallback, files, CancellationToken::new()).expect("shared"))
    }

    #[test]
    fn busy_script_sessions_are_not_swept() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared(dir.path());
        let call = s.cli_begin("render-bot");
        let id = call.caller.session.clone();
        s.sweep_cli(Duration::ZERO);
        assert!(s.session_live(&id), "a session with a call running is not idle");
        // A second call by the same name shares the session.
        let second = s.cli_begin("render-bot");
        assert_eq!(second.caller.session, id);
        drop(call);
        s.sweep_cli(Duration::ZERO);
        assert!(s.session_live(&id), "still one call running");
        drop(second);
        s.sweep_cli(Duration::from_secs(60));
        assert!(s.session_live(&id), "just finished: not idle yet");
        s.sweep_cli(Duration::ZERO);
        assert!(!s.session_live(&id), "idle and done: ended");
        // The next call opens a fresh session.
        let again = s.cli_begin("render-bot");
        assert_ne!(again.caller.session, id);
    }

    #[test]
    fn launch_codes_are_one_time_and_not_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared(dir.path());
        let token = s.token();
        assert!(!s.redeem_launch_code(&token), "the bearer token is not a launch code");
        assert!(!s.session_matches(&token), "the bearer token is not the session");
        let code = s.mint_launch_code().unwrap();
        assert_ne!(code, token);
        assert!(s.redeem_launch_code(&code));
        assert!(!s.redeem_launch_code(&code), "codes are one-time");
        let old_session = s.session_secret();
        let pending = s.mint_launch_code().unwrap();
        s.regenerate_token().unwrap();
        assert!(!s.session_matches(&old_session), "regenerate rotates the session");
        assert!(s.session_matches(&s.session_secret()));
        assert!(!s.redeem_launch_code(&pending), "regenerate drops outstanding codes");
        for _ in 0..(MAX_LAUNCH_CODES + 5) {
            s.mint_launch_code().unwrap();
        }
        assert_eq!(s.launch_codes.lock().unwrap().len(), MAX_LAUNCH_CODES);
    }

    #[test]
    fn the_launch_key_is_reusable_rotates_and_is_not_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared(dir.path());
        let key = s.launch_key();
        assert_eq!(key.len(), 64, "256 random bits, hex");
        assert_ne!(key, s.token());
        assert_ne!(key, s.session_secret());
        assert!(s.launch_key_matches(&key));
        assert!(s.launch_key_matches(&key), "the key is reusable");
        assert!(!s.launch_key_matches(&s.token()), "the bearer token is not the launch key");
        assert!(!s.launch_key_matches(""));
        assert!(!s.redeem_launch_code(&key), "the key is not a launch code");
        s.regenerate_token().unwrap();
        assert!(!s.launch_key_matches(&key), "regenerate rotates the key");
        assert!(s.launch_key_matches(&s.launch_key()));
    }

    #[test]
    fn a_failed_regenerate_keeps_the_old_token_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared_with(dir.path(), true);
        s.write_server_file().unwrap();
        let (token, key, session) = (s.token(), s.launch_key(), s.session_secret());
        let code = s.mint_launch_code().unwrap();
        let (config, root) = (s.engine.config().path().to_path_buf(), s.engine.workspace().root().to_path_buf());
        // server.json cannot be replaced: a non-empty folder sits in its place.
        let server_json = s.engine.workspace().server_file();
        std::fs::remove_file(&server_json).unwrap();
        std::fs::create_dir_all(server_json.join("blocker")).unwrap();
        assert!(s.regenerate_token().is_err());
        assert_eq!(s.token(), token, "memory keeps the old token");
        assert!(s.launch_key_matches(&key) && s.session_matches(&session), "and the old key and session");
        assert_eq!(s.engine.token().unwrap(), token, "the config dir has the old token back");
        assert_eq!(live::read_launch_record(&config, &root).unwrap().key, key, "the launch-key file has the old key back");
        assert!(s.redeem_launch_code(&code), "outstanding codes stay valid");

        // Once server.json can be written, every copy moves together.
        std::fs::remove_dir_all(&server_json).unwrap();
        let fresh = s.regenerate_token().unwrap();
        assert_eq!(s.token(), fresh);
        assert_eq!(s.engine.workspace().read_server_info().unwrap().unwrap().token, fresh);
        assert_eq!(s.engine.token().unwrap(), fresh);
        assert_eq!(live::read_launch_record(&config, &root).unwrap().key, s.launch_key());
        assert!(!s.launch_key_matches(&key));
        // Shutdown removes both files.
        s.cleanup();
        assert!(!server_json.exists());
        assert!(live::read_launch_record(&config, &root).is_none());
    }

    #[test]
    fn concurrent_regenerations_leave_every_copy_agreeing() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared_with(dir.path(), true);
        s.write_server_file().unwrap();
        let (config, root) = (s.engine.config().path().to_path_buf(), s.engine.workspace().root().to_path_buf());
        // A double-clicked "Regenerate" (or two windows) sends requests at
        // once: each round starts several together; then every copy agrees.
        for round in 0..8 {
            let start = Arc::new(std::sync::Barrier::new(6));
            let threads: Vec<_> = (0..6)
                .map(|_| {
                    let (s, start) = (s.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        s.regenerate_token().unwrap();
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap();
            }
            let token = s.token();
            assert_eq!(s.engine.token().unwrap(), token, "round {round}: the config dir has the live token");
            assert_eq!(s.engine.workspace().read_server_info().unwrap().unwrap().token, token, "round {round}: server.json too");
            assert_eq!(live::read_launch_record(&config, &root).unwrap().key, s.launch_key(), "round {round}: the launch-key file has the live key");
        }
    }

    #[test]
    fn a_regeneration_waits_for_the_one_in_progress() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared_with(dir.path(), true);
        s.write_server_file().unwrap();
        let before = s.token();
        let in_progress = s.regen.lock().unwrap();
        let second = {
            let s = s.clone();
            std::thread::spawn(move || s.regenerate_token().unwrap())
        };
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.token(), before, "the second regeneration waits");
        assert_eq!(s.engine.token().unwrap(), before, "and writes nothing meanwhile");
        drop(in_progress);
        let fresh = second.join().unwrap();
        assert_eq!((s.token(), s.engine.token().unwrap()), (fresh.clone(), fresh));
    }

    #[test]
    fn constant_time() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(!constant_time_eq(b"", b""));
    }
}
