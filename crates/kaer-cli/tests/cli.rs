//! End-to-end tests of the `kaer-studio` binary with temporary
//! KAER_STUDIO_HOME / KAER_STUDIO_CONFIG folders.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// The `kaer-studio` binary cargo built for these tests.
fn bin() -> PathBuf {
    if let Some(p) = option_env!("CARGO_BIN_EXE_kaer-studio") {
        return PathBuf::from(p);
    }
    if let Some(p) = std::env::var_os("CARGO_BIN_EXE_kaer-studio") {
        return PathBuf::from(p);
    }
    // target/<profile>/deps/cli-<hash> → target/<profile>/kaer-studio
    let exe = std::env::current_exe().expect("test exe");
    let profile_dir = exe.parent().and_then(Path::parent).expect("target dir");
    let p = profile_dir.join(format!("kaer-studio{}", std::env::consts::EXE_SUFFIX));
    assert!(p.is_file(), "kaer-studio binary not found at {}", p.display());
    p
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        Env { dir: tempfile::tempdir().expect("tempdir") }
    }

    fn workspace(&self) -> PathBuf {
        self.dir.path().join("ws")
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(bin());
        c.env("KAER_STUDIO_HOME", self.workspace())
            .env("KAER_STUDIO_CONFIG", self.dir.path().join("cfg"))
            .env("HOME", self.dir.path().join("home"))
            .env_remove("KAER_STUDIO_UI")
            .env_remove("RUST_LOG")
            .current_dir(self.dir.path());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).stdin(Stdio::null()).output().expect("kaer-studio runs")
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Write MCP lines to `kaer-studio mcp`, close stdin, collect stdout lines.
fn mcp_session(env: &Env, extra: &[&str], lines: &[Value]) -> Vec<Value> {
    finish_mcp(spawn_mcp(env, extra), lines)
}

fn spawn_mcp(env: &Env, extra: &[&str]) -> Child {
    env.cmd()
        .arg("mcp")
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp")
}

/// Write MCP lines to a running `kaer-studio mcp`, close stdin, collect stdout lines.
fn finish_mcp(mut child: Child, lines: &[Value]) -> Vec<Value> {
    {
        let mut stdin = child.stdin.take().unwrap();
        for l in lines {
            writeln!(stdin, "{l}").unwrap();
        }
        // stdin drops here: EOF ends the session once requests are answered.
    }
    let out = child.wait_with_output().expect("mcp exits");
    assert!(out.status.success(), "mcp failed: {}", text(&out.stderr));
    text(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("stdout must be JSON only: {l:?} ({e})")))
        .collect()
}

fn handshake() -> Vec<Value> {
    vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "cli-test", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ]
}

fn tools_in(replies: &[Value]) -> usize {
    let list = replies.iter().find(|r| r["id"] == 2).expect("tools/list reply");
    list["result"]["tools"].as_array().map(Vec::len).unwrap_or(0)
}

#[test]
fn call_guide_in_process() {
    let env = Env::new();
    let out = env.run(&["call", "guide"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).len() > 100, "guide text on stdout");

    let out = env.run(&["call", "guide", "{}", "--json"]);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).expect("--json prints JSON");
    assert_eq!(v["ok"], true);
    assert!(v["images"].is_array());

    // Tool errors: exit 1, the error line on stderr, nothing on stdout.
    let out = env.run(&["call", "eidt", "{}"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("not_found"), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("edit"), "did-you-mean hint");
    assert!(out.stdout.is_empty());

    // Bad JSON arguments.
    let out = env.run(&["call", "guide", "{nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("JSON"));

    // Arguments from stdin.
    let mut child = env.cmd().args(["call", "guide", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{\"topic\":\"tools\"}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(!out.stdout.is_empty());
}

#[test]
fn mcp_stdio_in_process_lists_17_tools() {
    let env = Env::new();
    let replies = mcp_session(&env, &[], &handshake());
    assert_eq!(tools_in(&replies), 17);
    let init = replies.iter().find(|r| r["id"] == 1).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "kaer-studio");

    // --agent renames the session; a tool call works.
    let mut lines = handshake();
    lines.push(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "guide", "arguments": {}}}));
    let replies = mcp_session(&env, &["--agent", "Night Painter"], &lines);
    let call = replies.iter().find(|r| r["id"] == 3).expect("tools/call reply");
    assert_ne!(call["result"]["isError"], true, "{call}");
}

#[test]
fn doctor_runs() {
    let env = Env::new();
    let out = env.run(&["doctor"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "doctor failed:\n{stdout}\n{}", text(&out.stderr));
    for what in ["workspace", "config", "token", "server", "ffmpeg", "fonts", "mcp", "skills"] {
        assert!(stdout.lines().any(|l| l.contains(what)), "doctor reports {what}:\n{stdout}");
    }
    assert!(stdout.contains("17 tools"), "{stdout}");
    assert!(stdout.contains("not running"), "{stdout}");
}

#[test]
fn open_without_a_server_says_how_to_start_one() {
    let env = Env::new();
    for args in [&["open"][..], &["open", "--print"]] {
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("kaer-studio serve"), "{}", text(&out.stderr));
        assert!(out.stdout.is_empty(), "no sign-in link without a server");
    }
}

#[test]
fn skills_commands() {
    let env = Env::new();
    let out = env.run(&["skills", "list"]);
    assert!(out.status.success());
    let s = text(&out.stdout);
    assert!(s.lines().filter(|l| l.contains("builtin")).count() >= 10, "{s}");
    assert!(s.contains("painting"));
    let out = env.run(&["skills", "show", "painting"]);
    assert!(out.status.success());
    assert!(text(&out.stdout).contains("name: painting"));
    let out = env.run(&["skills", "show", "paintng"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("painting"), "did-you-mean");
    let out = env.run(&["skills", "path"]);
    assert!(out.status.success());
    assert!(text(&out.stdout).contains("cfg"));
}

#[test]
fn connect_prints_and_writes() {
    let env = Env::new();
    let out = env.run(&["connect", "claude-code"]);
    assert!(out.status.success());
    let s = text(&out.stdout);
    assert!(s.starts_with("claude mcp add kaer-studio -- "), "{s}");
    assert!(s.trim_end().ends_with(" mcp"), "{s}");

    let out = env.run(&["connect", "codex"]);
    assert!(text(&out.stdout).contains("[mcp_servers.kaer-studio]"));

    let cursor = env.dir.path().join("home").join(".cursor").join("mcp.json");
    std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    std::fs::write(&cursor, r#"{"mcpServers": {"other": {"command": "other-server"}}}"#).unwrap();
    let out = env.run(&["connect", "cursor", "--write"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["other"]["command"], "other-server", "other servers are kept");
    assert_eq!(v["mcpServers"]["kaer-studio"]["args"][0], "mcp");
    assert!(std::fs::read_dir(cursor.parent().unwrap()).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("kaer-backup")));
    let out = env.run(&["connect", "cursor", "--write"]);
    assert!(text(&out.stdout).contains("already"));

    let out = env.run(&["connect", "vscode", "--write"]);
    assert!(out.status.success());
    let v: Value = serde_json::from_str(&std::fs::read_to_string(env.dir.path().join(".vscode").join("mcp.json")).unwrap()).unwrap();
    assert_eq!(v["servers"]["kaer-studio"]["type"], "stdio");

    let out = env.run(&["connect", "json", "--write"]);
    assert_eq!(out.status.code(), Some(1));
}

/// Poll for `server.json` to appear.
fn wait_for_server_file(ws: &Path) -> Value {
    let path = ws.join(".kaer").join("server.json");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        if let Ok(t) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                return v;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("server.json did not appear");
}

#[cfg(unix)]
#[test]
fn serve_then_call_and_mcp_through_it() {
    let env = Env::new();
    let mut serve = env.cmd().args(["serve", "--port", "0"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let info = wait_for_server_file(&env.workspace());
    let port = info["port"].as_u64().unwrap();
    let token = info["token"].as_str().unwrap().to_string();
    let mut banner = String::new();
    BufReader::new(serve.stdout.take().unwrap()).read_line(&mut banner).unwrap();
    assert!(banner.starts_with("Kaer Studio "), "{banner}");

    // A second serve refuses.
    let out = env.run(&["serve", "--port", "0"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("already running"));

    // call goes through the live server as a script caller.
    assert_call_joins(&env, port as u16, &token);

    // `open --print` prints a one-time sign-in link for the person; it signs in once.
    assert_open_signs_in(&env, port as u16, &info);

    // mcp proxies to it: same 17 tools, and the agent shows up in presence while connected.
    let replies = mcp_session(&env, &["--agent", "proxy-test"], &handshake());
    assert_eq!(tools_in(&replies), 17);
    let state = http_state(port as u16, &token);
    let agent = state["sessions"].as_array().unwrap().iter().find(|s| s["name"] == "Proxy Test").cloned().expect("proxied agent session");
    assert_eq!(agent["state"], "left", "EOF ends the proxied session (DELETE)");

    // Ctrl-C: graceful shutdown removes server.json.
    assert!(stop_with(&mut serve, "-INT").success(), "serve exits 0 after Ctrl-C");
    assert!(!env.workspace().join(".kaer").join("server.json").exists(), "server.json removed");
}

/// Send `signal` (a `kill` flag such as `-TERM`) to `child`; wait up to 30 s for it to exit.
#[cfg(unix)]
fn stop_with(child: &mut Child, signal: &str) -> std::process::ExitStatus {
    let status = Command::new("kill").args([signal, &child.id().to_string()]).status().unwrap();
    assert!(status.success());
    let started = Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return s;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "the process did not stop on {signal}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(unix)]
#[test]
fn mcp_in_process_serves_the_workspace_while_it_runs() {
    let env = Env::new();
    let child = spawn_mcp(&env, &[]);
    let info = wait_for_server_file(&env.workspace());
    assert_eq!(info["pid"].as_u64(), Some(u64::from(child.id())), "this mcp process serves the workspace: {info}");
    let port = info["port"].as_u64().unwrap() as u16;
    let token = info["token"].as_str().unwrap().to_string();

    // Other commands join this engine instead of opening a second one.
    assert_call_joins(&env, port, &token);
    assert_open_signs_in(&env, port, &info);

    // The stdio session works as before; EOF stops the server too.
    let replies = finish_mcp(child, &handshake());
    assert_eq!(tools_in(&replies), 17);
    assert!(!env.workspace().join(".kaer").join("server.json").exists(), "server.json removed");

    // SIGTERM (how clients often stop a stdio server) also shuts down cleanly.
    let mut child = spawn_mcp(&env, &[]);
    wait_for_server_file(&env.workspace());
    assert!(stop_with(&mut child, "-TERM").success(), "mcp exits 0 after SIGTERM");
    assert!(!env.workspace().join(".kaer").join("server.json").exists(), "server.json removed on SIGTERM");
}

/// JSON lines a running `kaer-studio mcp` writes, read on a thread so a test
/// can wait for a reply with a timeout.
fn stdout_lines(child: &mut Child) -> std::sync::mpsc::Receiver<Value> {
    let out = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let v = serde_json::from_str::<Value>(&line).unwrap_or_else(|e| panic!("stdout must be JSON only: {line:?} ({e})"));
            if tx.send(v).is_err() {
                break;
            }
        }
    });
    rx
}

/// The reply to request `id` (within 60 s).
fn reply_to(rx: &std::sync::mpsc::Receiver<Value>, id: u64) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let v = rx.recv_timeout(left).unwrap_or_else(|_| panic!("no reply to request {id}"));
        if v["id"] == id {
            return v;
        }
    }
}

#[cfg(unix)]
#[test]
fn a_proxy_keeps_working_after_the_server_it_joined_exits() {
    let env = Env::new();
    let mut serve = env.cmd().args(["serve", "--port", "0"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let first = wait_for_server_file(&env.workspace());
    assert_eq!(first["pid"].as_u64(), Some(u64::from(serve.id())));
    let mut child = spawn_mcp(&env, &["--agent", "survivor"]);
    let mut stdin = child.stdin.take().unwrap();
    let rx = stdout_lines(&mut child);
    for l in handshake() {
        writeln!(stdin, "{l}").unwrap();
    }
    assert_eq!(tools_in(&[reply_to(&rx, 2)]), 17, "joined the running server");

    // The server's process exits; the next call still works: the proxy runs
    // the engine itself and replays the handshake there.
    assert!(stop_with(&mut serve, "-TERM").success());
    let call = |id: u64| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "guide", "arguments": {}}});
    writeln!(stdin, "{}", call(3)).unwrap();
    let r = reply_to(&rx, 3);
    assert!(r.get("error").is_none() && r["result"]["isError"] != true, "{r}");
    let info = wait_for_server_file(&env.workspace());
    assert_eq!(info["pid"].as_u64(), Some(u64::from(child.id())), "this proxy serves the workspace now: {info}");
    // Other commands join it, and later calls keep working.
    assert_call_joins(&env, info["port"].as_u64().unwrap() as u16, info["token"].as_str().unwrap());
    writeln!(stdin, "{}", call(4)).unwrap();
    let r = reply_to(&rx, 4);
    assert!(r.get("error").is_none(), "{r}");

    // EOF ends the session and stops that engine cleanly.
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert!(!env.workspace().join(".kaer").join("server.json").exists(), "server.json removed");
    assert!(!env.workspace().join(".kaer").join("takeover.lock").exists(), "the takeover lock is released");
}

/// `kaer-studio call` runs in the live server on `port` (as a script caller).
fn assert_call_joins(env: &Env, port: u16, token: &str) {
    let out = env.run(&["call", "guide"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let state = http_state(port, token);
    assert!(
        state["sessions"].as_array().unwrap().iter().any(|s| s["kind"] == "cli" && s["name"] == "CLI"),
        "the call ran in the server: {state}"
    );
}

/// `kaer-studio open --print` prints a one-time sign-in link: a launch code
/// the reusable key (kept in the config dir, not in server.json) was traded
/// for. Each link sets the person's cookie once; each run makes a new one.
fn assert_open_signs_in(env: &Env, port: u16, info: &Value) {
    assert!(info.get("launch_key").is_none(), "server.json carries no launch key: {info}");
    let key_dir = env.dir.path().join("cfg").join("launch");
    let key_file = std::fs::read_dir(&key_dir).expect("the launch-key folder").flatten().next().expect("a launch-key file").path();
    let record: Value = serde_json::from_str(&std::fs::read_to_string(&key_file).unwrap()).unwrap();
    let key = record["key"].as_str().expect("the launch key").to_string();
    let origin = format!("http://127.0.0.1:{port}");
    let mut paths = Vec::new();
    for _ in 0..2 {
        let out = env.run(&["open", "--print"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let url = text(&out.stdout).trim_end().to_string();
        assert!(url.starts_with(&format!("{origin}/auth?code=")) && url.ends_with("&next=/"), "{url}");
        assert!(!url.contains(&key), "the reusable key never goes in the link: {url}");
        let path = url[origin.len()..].to_string();
        let (head, _) = http_get(port, &path, None);
        assert!(head.starts_with("HTTP/1.1 302"), "{head}");
        assert!(head.to_ascii_lowercase().contains(&format!("set-cookie: kaer_session_{port}=")), "{head}");
        let (head, _) = http_get(port, &path, None);
        assert!(head.starts_with("HTTP/1.1 401"), "the link works once: {head}");
        paths.push(path);
    }
    assert_ne!(paths[0], paths[1], "a fresh code every time");
}

/// `GET /api/state` as a script caller.
fn http_state(port: u16, token: &str) -> Value {
    let (head, body) = http_get(port, "/api/state", Some(token));
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    serde_json::from_str(&body).expect("state JSON")
}

/// A raw HTTP/1.1 GET (no async runtime needed): the response head and body.
fn http_get(port: u16, path: &str, token: Option<&str>) -> (String, String) {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n").unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = text(&raw);
    let (head, body) = raw.split_once("\r\n\r\n").expect("http response");
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_string() };
    (head.to_string(), body)
}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 {
            break;
        }
        out.push_str(&rest[..n]);
        body = rest[n..].trim_start_matches("\r\n");
    }
    out
}
