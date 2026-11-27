//! `<workspace>/.kaer/server.json`: what a running server writes about itself
//! for agents and scripts (pid, port, bearer token, version, start time), and
//! finding a live server for a workspace from it: the file, its pid, and an
//! authenticated `GET /api/state` with a short timeout.
//!
//! The person's launch key is never in the workspace. The server keeps it in
//! the per-user config dir, `<config>/launch/<workspace id>.json` (0600, in a
//! 0700 folder, next to the person's API keys), for the desktop app and
//! `kaer-studio open`. They trade it at `POST /auth/code` for a one-time
//! launch code ([`sign_in_code`]), so the reusable key never appears in a URL,
//! an argument list or browser history either.

use kaer_core::{KaerError, Result};
use kaer_store::config::random_token;
use kaer_store::workspace::{KAER_DIR, SERVER_FILE};
use kaer_store::ServerInfo;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long the liveness probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
/// How long trading the launch key for a code may take.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(5);
/// Largest `POST /auth/code` response read.
const EXCHANGE_MAX: u64 = 16 * 1024;

/// Folder of the per-user config dir that holds launch-key files.
pub const LAUNCH_DIR: &str = "launch";
/// Request header carrying the launch key to `POST /auth/code`. It is not on
/// the CORS allow-list, so no web page can send it.
pub const LAUNCH_KEY_HEADER: &str = "x-kaer-launch-key";

/// The contents of `server.json`: [`ServerInfo`], what agents and scripts use.
/// (Servers before the per-user launch-key file also wrote the person's key
/// here; such a field is ignored.)
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveServer {
    /// Pid, port, bearer token, version and start time.
    #[serde(flatten)]
    pub info: ServerInfo,
}

impl LiveServer {
    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.info.port)
    }

    /// `http://127.0.0.1:<port>/auth?code=<code>&next=/`: the one-time sign-in
    /// link of a launch code from [`sign_in_code`]. Never hand it to an agent.
    pub fn sign_in_url(&self, code: &str) -> String {
        format!("{}/auth?code={code}&next=/", self.url())
    }
}

/// A live server already running for the workspace at `workspace_root`.
pub async fn find_live(workspace_root: &Path) -> Option<LiveServer> {
    let path = workspace_root.join(KAER_DIR).join(SERVER_FILE);
    let bytes = tokio::fs::read(&path).await.ok()?;
    let live: LiveServer = serde_json::from_slice(&bytes).ok()?;
    let info = &live.info;
    if info.port == 0 || info.token.is_empty() {
        return None;
    }
    let pid = info.pid;
    if !tokio::task::spawn_blocking(move || pid_alive(pid)).await.unwrap_or(true) {
        return None;
    }
    match tokio::time::timeout(PROBE_TIMEOUT, probe(info.port, &info.token)).await {
        Ok(true) => Some(live),
        _ => None,
    }
}

// ───────────────────────────── the launch-key file ─────────────────────────────

/// `<config>/launch/<workspace id>.json`: the person's launch key of the server
/// running for one workspace, and what identifies that server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LaunchRecord {
    /// The workspace's canonical root.
    pub workspace: PathBuf,
    /// Server process id.
    pub pid: u32,
    /// Port on 127.0.0.1.
    pub port: u16,
    /// Server start time, Unix ms (as in `server.json`).
    pub started_ms: i64,
    /// The launch key (64 hex chars).
    pub key: String,
}

/// Where the server of `workspace_root` keeps the person's launch key, in the
/// per-user config dir `config_dir`: `<config>/launch/<id>.json`, the id being
/// a hash of the canonical workspace root.
pub fn launch_key_file(config_dir: &Path, workspace_root: &Path) -> PathBuf {
    let id = kaer_store::assets::hash_bytes(canonical(workspace_root).to_string_lossy().as_bytes());
    config_dir.join(LAUNCH_DIR).join(format!("{id}.json"))
}

/// `root` with symlinks and `..` resolved (as given when it cannot be resolved).
pub(crate) fn canonical(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// The person's launch key for `live`, the server of `workspace_root`, from
/// its file in the per-user config dir `config_dir` — only when that file
/// names this very server (workspace, pid, port and start time). `None` for
/// an older server, one using another config dir, or a stale file.
pub fn read_launch_key(config_dir: &Path, workspace_root: &Path, live: &LiveServer) -> Option<String> {
    let rec = read_launch_record(config_dir, workspace_root)?;
    let i = &live.info;
    let same = rec.workspace == canonical(workspace_root) && rec.pid == i.pid && rec.port == i.port && rec.started_ms == i.started_ms;
    (same && !rec.key.is_empty()).then_some(rec.key)
}

/// The launch-key file of `workspace_root`, if it exists and parses.
pub(crate) fn read_launch_record(config_dir: &Path, workspace_root: &Path) -> Option<LaunchRecord> {
    let bytes = std::fs::read(launch_key_file(config_dir, workspace_root)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Write the launch-key file atomically (0600, in a 0700 `launch` folder).
pub(crate) fn write_launch_record(config_dir: &Path, rec: &LaunchRecord) -> Result<()> {
    let dir = config_dir.join(LAUNCH_DIR);
    private_dir(&dir).map_err(|e| KaerError::io(format!("could not create {}: {e}", dir.display())))?;
    write_atomic(&launch_key_file(config_dir, &rec.workspace), &serde_json::to_vec_pretty(rec)?)
}

/// Remove the launch-key file of `workspace_root` when it is still the one of
/// the server `pid` on `port` (a newer server may have replaced it).
pub(crate) fn remove_launch_record(config_dir: &Path, workspace_root: &Path, pid: u32, port: u16) {
    let Some(rec) = read_launch_record(config_dir, workspace_root) else { return };
    if rec.pid == pid && rec.port == port {
        let path = launch_key_file(config_dir, workspace_root);
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %path.display(), error = %e, "could not remove the launch-key file");
            }
        }
    }
}

/// Put `token` back as the config dir's bearer token (`<config>/token`, 0600).
pub(crate) fn restore_token(config_dir: &Path, token: &str) -> Result<()> {
    write_atomic(&config_dir.join(kaer_store::config::TOKEN_FILE), token.as_bytes())
}

// ───────────────────────────── the takeover lock ─────────────────────────────

/// The takeover lock's file in `<workspace>/.kaer/` (see [`TakeoverLock`]).
pub const TAKEOVER_LOCK: &str = "takeover.lock";
/// A takeover lock older than this is stale (its holder hung or crashed).
const TAKEOVER_STALE: Duration = Duration::from_secs(30);

/// Held by the one process that starts an engine for a workspace after the
/// server it was using went away (a `kaer-studio mcp` proxy, the desktop
/// app), so the others join that engine instead of opening a second one on
/// the same workspace. `<workspace>/.kaer/takeover.lock`, created exclusively
/// with the holder's pid and removed on drop; a lock of a dead pid, or older
/// than 30 s, is broken. Hold it until the new server has written
/// `server.json` (that is, until [`crate::serve`] returns), and look for a
/// live server again once it is taken: another process may have just finished.
#[derive(Debug)]
pub struct TakeoverLock(PathBuf);

impl TakeoverLock {
    /// Take the lock of the workspace at `workspace_root`; `None` while
    /// another live process holds it (or `.kaer` cannot be written).
    pub fn acquire(workspace_root: &Path) -> Option<TakeoverLock> {
        let dir = workspace_root.join(KAER_DIR);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(TAKEOVER_LOCK);
        for _ in 0..2 {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let _ = write!(f, "{}", std::process::id());
                    return Some(TakeoverLock(path));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && takeover_lock_is_stale(&path) => {
                    let _ = std::fs::remove_file(&path);
                }
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for TakeoverLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn takeover_lock_is_stale(path: &Path) -> bool {
    let old = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > TAKEOVER_STALE);
    let pid = std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse::<u32>().ok());
    old || pid.is_some_and(|p| !pid_alive(p))
}

// ───────────────────────────── trading the key ─────────────────────────────

/// Trade `key` for a fresh one-time launch code at the server on `port`:
/// `POST /auth/code` with the key in the [`LAUNCH_KEY_HEADER`] header. The
/// code signs the person in once at `/auth?code=…` ([`LiveServer::sign_in_url`]).
pub async fn exchange_launch_key(port: u16, key: &str) -> Result<String> {
    match tokio::time::timeout(EXCHANGE_TIMEOUT, post_auth_code(port, key)).await {
        Ok(r) => r,
        Err(_) => Err(KaerError::timeout(format!("the studio on port {port} did not answer the sign-in request")).with_hint("check that it is still running, then try again")),
    }
}

/// A one-time launch code for the person at `live`, the server of
/// `workspace_root`: its launch key from the per-user config dir
/// `config_dir`, traded at `POST /auth/code`. Errors say what to do.
pub async fn sign_in_code(config_dir: &Path, workspace_root: &Path, live: &LiveServer) -> Result<String> {
    let Some(key) = read_launch_key(config_dir, workspace_root, live) else {
        let i = &live.info;
        return Err(KaerError::not_found(format!(
            "no sign-in key for the studio at {} (pid {}, version {}) in {}",
            live.url(),
            i.pid,
            i.version,
            config_dir.join(LAUNCH_DIR).display()
        ))
        .with_hint("it is an older version or uses another config folder: restart it, or use the same --config"));
    };
    exchange_launch_key(live.info.port, &key).await
}

async fn post_auth_code(port: u16, key: &str) -> Result<String> {
    let unreachable = |e: std::io::Error| KaerError::io(format!("could not reach the studio on port {port}: {e}")).with_hint("check that it is still running");
    let mut conn = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.map_err(unreachable)?;
    let req = format!(
        "POST /auth/code HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{LAUNCH_KEY_HEADER}: {key}\r\nAccept: application/json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    conn.write_all(req.as_bytes()).await.map_err(unreachable)?;
    let mut raw = Vec::new();
    (&mut conn).take(EXCHANGE_MAX).read_to_end(&mut raw).await.map_err(unreachable)?;
    let Some((status, body)) = parse_response(&raw) else {
        return Err(KaerError::io(format!("the studio on port {port} sent an unreadable answer to the sign-in request")));
    };
    match status {
        200 => {}
        401 | 403 => {
            return Err(KaerError::denied(format!("the studio on port {port} refused the sign-in key"))
                .with_hint("it may have restarted or rotated its token: try again"))
        }
        404 | 405 => {
            return Err(KaerError::unsupported(format!("the studio on port {port} is an older version that cannot hand out sign-in links"))
                .with_hint("restart it (quit the app or stop `kaer-studio serve`), then try again"))
        }
        s => return Err(KaerError::io(format!("the studio on port {port} answered HTTP {s} to the sign-in request"))),
    }
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    v["code"]
        .as_str()
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .ok_or_else(|| KaerError::io(format!("the studio on port {port} sent no launch code")))
}

/// Status and body (de-chunked) of a raw HTTP/1.1 response. Chunks are joined
/// as bytes before the body is decoded (chunk sizes count bytes, and a
/// character may straddle two chunks), so no size can split a character.
fn parse_response(raw: &[u8]) -> Option<(u16, String)> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let body = &raw[end + 4..];
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked { dechunk(body) } else { body.to_vec() };
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

/// The data of a chunked body; a size past the end (or unreadable) ends it.
fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = body.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&body[..eol]);
        let n = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        let rest = &body[eol + 2..];
        if n == 0 || n > rest.len() {
            break;
        }
        out.extend_from_slice(&rest[..n]);
        let after = &rest[n..];
        body = after.strip_prefix(b"\r\n".as_slice()).unwrap_or(after);
    }
    out
}

// ───────────────────────────── files ─────────────────────────────

/// Write `server.json` at `path` atomically, owner-only (it holds the bearer token).
pub(crate) fn write_server_file(path: &Path, live: &LiveServer) -> Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(live)?)
}

/// Write `bytes` to `path` atomically: a randomly named temp file next to it
/// (so a crashed writer's leftover never blocks a later write), then a rename
/// over it. Readable only by the owner (0600 on unix).
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| KaerError::invalid(format!("no parent directory for {}", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| KaerError::io(format!("could not create {}: {e}", dir.display())))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp-{}", random_token()?));
    let written = write_private(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        KaerError::io(format!("could not write {}: {e}", path.display()))
    })
}

/// Create `path` (it must not exist) with owner-only permissions on unix,
/// write `bytes` and flush them to disk.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Create `dir` (and missing parents), owner-only on unix (0700).
fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

/// `GET /api/state` with the bearer token answers 200.
async fn probe(port: u16, token: &str) -> bool {
    let Ok(mut conn) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else { return false };
    let req = format!(
        "GET /api/state HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    if conn.write_all(req.as_bytes()).await.is_err() {
        return false;
    }
    let mut head = [0u8; 64];
    let mut got = 0;
    while got < 12 {
        match conn.read(&mut head[got..]).await {
            Ok(0) | Err(_) => return false,
            Ok(n) => got += n,
        }
    }
    let line = String::from_utf8_lossy(&head[..got]);
    line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200")
}

/// True when a process with `pid` exists (always true for our own pid).
pub fn pid_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            // Cannot tell: let the HTTP probe decide.
            .unwrap_or(true)
    }
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(true)
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ServerInfo {
        ServerInfo { pid: 7, port: 4777, token: "t".repeat(64), version: "0.1.0".into(), started_ms: 1 }
    }

    #[test]
    fn own_pid_is_alive() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
    }

    #[test]
    fn server_file_round_trips_privately_and_reads_older_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KAER_DIR).join(SERVER_FILE);
        let live = LiveServer { info: info() };
        write_server_file(&path, &live).unwrap();
        let back: LiveServer = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back, live);
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["port"], 4777, "flat, like ServerInfo: {raw}");
        assert!(raw.get("launch_key").is_none(), "the person's key is not in the workspace: {raw}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Rewriting replaces the file and leaves no temp files behind.
        write_server_file(&path, &live).unwrap();
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from(SERVER_FILE)]);
        // A file an older server wrote (with its launch key) still reads; the key is ignored.
        let mut old = raw.clone();
        old["launch_key"] = serde_json::json!("k".repeat(64));
        let old: LiveServer = serde_json::from_value(old).unwrap();
        assert_eq!(old, live);
    }

    #[test]
    fn a_crashed_writers_leftover_never_blocks_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KAER_DIR).join(SERVER_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Temp files of a writer that died before its rename, named after this
        // process's pid (pids are reused), as a pid-based name would be.
        let pid = std::process::id();
        for seq in 0..64 {
            std::fs::write(path.with_file_name(format!(".{SERVER_FILE}.tmp-{pid}-{seq}")), b"{").unwrap();
        }
        let live = LiveServer { info: info() };
        write_server_file(&path, &live).unwrap();
        let back: LiveServer = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back, live);
    }

    #[test]
    fn the_launch_key_file_is_private_per_workspace_and_names_its_server() {
        let dir = tempfile::tempdir().unwrap();
        let (cfg, ws, other) = (dir.path().join("cfg"), dir.path().join("ws"), dir.path().join("other"));
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let live = LiveServer { info: info() };
        let rec = LaunchRecord { workspace: canonical(&ws), pid: 7, port: 4777, started_ms: 1, key: "k".repeat(64) };
        write_launch_record(&cfg, &rec).unwrap();
        let file = launch_key_file(&cfg, &ws);
        assert!(file.starts_with(cfg.join(LAUNCH_DIR)), "{}", file.display());
        assert_ne!(file, launch_key_file(&cfg, &other), "one file per workspace");
        assert_eq!(launch_key_file(&cfg, &ws.join("..").join("ws")), file, "named after the canonical root");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(cfg.join(LAUNCH_DIR)).unwrap().permissions().mode() & 0o777, 0o700);
        }
        assert_eq!(read_launch_key(&cfg, &ws, &live).as_deref(), Some("k".repeat(64).as_str()));
        // Only for this very server: another pid, port or start time is a stale file.
        for changed in [
            ServerInfo { pid: 8, ..info() },
            ServerInfo { port: 4778, ..info() },
            ServerInfo { started_ms: 2, ..info() },
        ] {
            assert_eq!(read_launch_key(&cfg, &ws, &LiveServer { info: changed }), None);
        }
        assert_eq!(read_launch_key(&cfg, &other, &live), None, "another workspace has no key");
        assert_eq!(read_launch_key(&dir.path().join("cfg2"), &ws, &live), None, "another config dir has no key");
        // Removal only takes our own file.
        remove_launch_record(&cfg, &ws, 8, 4777);
        assert!(file.is_file(), "another server's file stays");
        remove_launch_record(&cfg, &ws, 7, 4777);
        assert!(!file.exists());
    }

    #[test]
    fn one_process_takes_over_and_a_dead_or_hung_holders_lock_is_broken() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let path = ws.join(KAER_DIR).join(TAKEOVER_LOCK);
        let lock = TakeoverLock::acquire(ws).expect("a free lock is taken");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), std::process::id().to_string());
        assert!(TakeoverLock::acquire(ws).is_none(), "held by a live process");
        drop(lock);
        assert!(!path.exists(), "released on drop");
        // A crashed holder: its pid no longer runs.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        std::fs::write(&path, dead.to_string()).unwrap();
        let lock = TakeoverLock::acquire(ws).expect("a dead holder's lock is broken");
        drop(lock);
        // A hung holder: alive, but the lock is older than 30 s.
        std::fs::write(&path, std::process::id().to_string()).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap();
        drop(f);
        assert!(TakeoverLock::acquire(ws).is_some(), "a stale lock is broken");
    }

    #[test]
    fn responses_parse_plain_and_chunked() {
        let plain = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 12\r\n\r\n{\"code\":\"c\"}";
        assert_eq!(parse_response(plain), Some((200, "{\"code\":\"c\"}".to_string())));
        let chunked = b"HTTP/1.1 401 Unauthorized\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked), Some((401, "hello world".to_string())));
        assert_eq!(parse_response(b"garbage"), None);
    }

    #[test]
    fn chunks_are_joined_as_bytes_and_bad_sizes_never_panic() {
        // A character split across two chunks (valid HTTP) comes out whole.
        let split = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\n\xC3\r\n1\r\n\xA9\r\n0\r\n\r\n";
        assert_eq!(parse_response(split), Some((200, "\u{e9}".to_string())));
        // Sizes past the end or inside garbage end the body instead of panicking.
        let short = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nff\r\nabc\r\n0\r\n\r\n";
        assert_eq!(parse_response(short), Some((200, String::new())));
        let junk = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n\xFF\xFE\r\n1\r\n\xE9\r\n0\r\n\r\n";
        assert!(parse_response(junk).is_some_and(|(status, _)| status == 200));
    }
}
