//! Hub: import formats, redaction, state transitions; stdio client against
//! small shell-script servers.

use kaer_mcp::*;
use parking_lot::Mutex;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn import_mcp_servers_format() {
    let text = r#"{
      "mcpServers": {
        "Image Gen": {"command": "npx", "args": ["-y", "image-gen", 3], "env": {"API_KEY": "sk-123", "N": 2}, "cwd": "/tmp"},
        "remote": {"url": "https://example.com/mcp?key=abc", "headers": {"Authorization": "Bearer xyz"}},
        "old": {"serverUrl": "https://example.com/sse", "type": "sse", "disabled": true},
        "typed": {"type": "streamable-http", "url": "http://127.0.0.1:9/mcp", "trusted": true, "timeout_s": 30}
      }
    }"#;
    let specs = parse_import(text).unwrap();
    let ids: Vec<&str> = specs.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["image-gen", "remote", "old", "typed"]);
    match &specs[0].transport {
        TransportSpec::Stdio { command, args, env, cwd } => {
            assert_eq!(command, "npx");
            assert_eq!(args, &["-y", "image-gen", "3"]);
            assert_eq!(env.get("API_KEY").map(String::as_str), Some("sk-123"));
            assert_eq!(env.get("N").map(String::as_str), Some("2"));
            assert_eq!(cwd.as_deref(), Some("/tmp"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(specs[0].name, "Image Gen");
    assert!(matches!(specs[1].transport, TransportSpec::Http { .. }));
    assert!(matches!(specs[2].transport, TransportSpec::Sse { .. }));
    assert!(!specs[2].enabled);
    assert!(specs[3].trusted);
    assert_eq!(specs[3].timeout(), Duration::from_secs(30));
    assert_eq!(specs[0].timeout(), Duration::from_secs(120));

    // Secrets never show in Debug, snapshots or summaries.
    let dbg = format!("{specs:?}");
    for secret in ["sk-123", "abc", "Bearer xyz"] {
        assert!(!dbg.contains(secret), "{secret} leaked: {dbg}");
    }
    let red = specs[1].redacted();
    assert!(!serde_json::to_string(&red).unwrap().contains("xyz"));
    assert_eq!(specs[1].transport.summary(), "https://example.com/mcp?***");
    assert_eq!(specs[0].transport.summary(), "npx -y image-gen 3");
}

#[test]
fn import_other_shapes() {
    // Bare map.
    let specs = parse_import(r#"{"a b": {"command": "x"}, "c": {"url": "http://localhost:1/mcp"}}"#).unwrap();
    assert_eq!(specs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a-b", "c"]);
    // VS Code style "servers".
    let specs = parse_import(r#"{"servers": {"one": {"type": "http", "url": "http://localhost:2/mcp"}}}"#).unwrap();
    assert_eq!(specs[0].id, "one");
    // Single entry.
    let specs = parse_import(r#"{"command": "solo"}"#).unwrap();
    assert_eq!(specs[0].id, "server");
    // Array of specs, ids from names, duplicates renamed.
    let text = r#"[
        {"name": "My Server", "transport": {"type": "stdio", "command": "a"}},
        {"name": "My Server", "command": "b"},
        {"id": "explicit", "name": "Whatever", "transport": {"type": "http", "url": "http://localhost:3/mcp"}, "enabled": false}
    ]"#;
    let specs = parse_import(text).unwrap();
    assert_eq!(specs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["my-server", "my-server-2", "explicit"]);
    assert!(!specs[2].enabled);
    // Our own connections.json round-trips.
    let file = ConnectionsFile::to_json(&specs);
    assert_eq!(ConnectionsFile::parse(&file).unwrap(), specs);
    let raw: serde_json::Value = serde_json::from_str(&file).unwrap();
    assert_eq!(raw["version"], 1);
    assert_eq!(raw["connections"][0]["transport"]["type"], "stdio");

    // Errors.
    for bad in [
        "not json",
        "42",
        "{}",
        r#"{"x": {"args": []}}"#,
        r#"{"x": {"url": "http://h", "type": "carrier-pigeon"}}"#,
        r#"{"x": 5}"#,
        r#"{"x": {"command": "a", "args": "b"}}"#,
    ] {
        let err = parse_import(bad).unwrap_err();
        assert!(matches!(err, McpError::Config(_)), "{bad}: {err:?}");
    }
}

type Events = Arc<Mutex<Vec<HubEvent>>>;

fn hub_with(specs: Vec<ConnectionSpec>) -> (Hub, Events) {
    let events: Events = Arc::default();
    let sink = events.clone();
    let options = HubOptions {
        initial_backoff: Duration::from_millis(50),
        max_backoff: Duration::from_millis(200),
        connect_timeout: Duration::from_secs(10),
        ..Default::default()
    };
    let hub = Hub::with_options(specs, Arc::new(move |e| sink.lock().push(e)), options);
    (hub, events)
}

async fn wait_state(hub: &Hub, id: &str, pred: impl Fn(&ConnectionState) -> bool) -> ConnectionState {
    for _ in 0..500 {
        let s = hub.state(id).unwrap();
        if pred(&s) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("state not reached; last: {:?}", hub.state(id));
}

fn stdio(command: &str, args: &[&str]) -> TransportSpec {
    TransportSpec::Stdio {
        command: command.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
        cwd: None,
    }
}

fn count_state(events: &Events, id: &str, want: &ConnectionState) -> usize {
    events
        .lock()
        .iter()
        .filter(|e| matches!(e, HubEvent::State { id: i, state } if i == id && state == want))
        .count()
}

#[tokio::test]
async fn missing_command_is_a_permanent_error() {
    let spec = ConnectionSpec::new("ghost", "Ghost", stdio("/definitely/not/here/kaer-mcp-test", &[]));
    let (hub, events) = hub_with(vec![spec]);
    assert_eq!(hub.state("ghost").unwrap(), ConnectionState::Connecting);
    hub.start_all();
    let state = wait_state(&hub, "ghost", |s| matches!(s, ConnectionState::Error { .. })).await;
    let ConnectionState::Error { message } = state else { unreachable!() };
    assert!(message.contains("command not found"), "{message}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(count_state(&events, "ghost", &ConnectionState::Connecting), 1, "no retry for permanent errors");
    assert!(matches!(hub.tools("ghost"), Err(McpError::NotReady { .. })));
    assert!(matches!(hub.call("ghost", "x", json!({}), None).await, Err(McpError::NotReady { .. })));
    assert!(matches!(hub.state("nope"), Err(McpError::UnknownConnection(_))));
}

#[cfg(unix)]
#[tokio::test]
async fn failing_command_retries_and_disable_stops() {
    let spec = ConnectionSpec::new("crash", "Crash", stdio("sh", &["-c", "echo boom >&2; exit 3"]));
    let (hub, events) = hub_with(vec![spec]);
    hub.start_all();
    let state = wait_state(&hub, "crash", |s| matches!(s, ConnectionState::Error { .. })).await;
    let ConnectionState::Error { message } = state else { unreachable!() };
    assert!(message.contains("exited with code 3"), "{message}");
    assert!(message.contains("boom"), "{message}");
    // Backoff retries.
    for _ in 0..300 {
        if count_state(&events, "crash", &ConnectionState::Connecting) >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(count_state(&events, "crash", &ConnectionState::Connecting) >= 2);
    let snap = hub.snapshot();
    assert_eq!(snap[0].stderr_tail, vec!["boom".to_string()]);

    hub.disable("crash").unwrap();
    assert_eq!(hub.state("crash").unwrap(), ConnectionState::Disabled);
    assert!(!hub.spec("crash").unwrap().enabled);
    let n = events.lock().len();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(events.lock().len(), n, "no activity once disabled");
    assert_eq!(hub.state("crash").unwrap(), ConnectionState::Disabled);

    hub.remove("crash").unwrap();
    assert!(hub.snapshot().is_empty());
    assert!(matches!(events.lock().last(), Some(HubEvent::Removed { id }) if id == "crash"));
}

/// A tiny stdio MCP server in sh: answers initialize (id 1), tools/list
/// (id 2) and one tools/call (id 3), then waits for EOF.
#[cfg(unix)]
const FAKE_SERVER: &str = r#"
read l; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"},"instructions":"hi"}}'
echo "fake server up" >&2
read l; read l; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}}'
read l; printf '%s\n' 'not json at all' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"pong"}]}}'
while read l; do :; done
"#;

#[cfg(unix)]
#[tokio::test]
async fn hub_ready_call_and_lifecycle() {
    let (hub, events) = hub_with(Vec::new());
    let spec = ConnectionSpec::new("fake", "Fake", stdio("sh", &["-c", FAKE_SERVER]));
    hub.add(spec.clone()).unwrap();
    assert!(matches!(hub.add(spec.clone()), Err(McpError::Config(_))), "duplicate id");
    wait_state(&hub, "fake", |s| *s == ConnectionState::Ready).await;
    let tools = hub.tools("fake").unwrap();
    assert_eq!(tools[0].name, "echo");
    let r = hub.call("fake", "echo", json!({}), None).await.unwrap();
    assert_eq!(r.joined_text(), "pong");
    let snap = &hub.snapshot()[0];
    assert_eq!(snap.server.as_ref().unwrap().name, "fake");
    assert_eq!(snap.instructions.as_deref(), Some("hi"));
    assert_eq!(snap.kind, "stdio");
    assert!(events.lock().iter().any(|e| matches!(e, HubEvent::ToolsChanged { id } if id == "fake")));
    let client = hub.client("fake").unwrap();
    assert_eq!(client.stderr_tail(), vec!["fake server up".to_string()]);

    // Disable closes the process.
    hub.disable("fake").unwrap();
    tokio::time::timeout(Duration::from_secs(5), client.closed()).await.expect("process closed");
    assert!(matches!(hub.tools("fake"), Err(McpError::NotReady { .. })));

    // Import adds with unique ids and connects.
    let ids = hub
        .import_json(r#"{"mcpServers": {"fake": {"command": "/definitely/not/here/x"}, "other": {"command": "/nope/y", "disabled": true}}}"#)
        .unwrap();
    assert_eq!(ids, ["fake-2", "other"]);
    assert_eq!(hub.state("other").unwrap(), ConnectionState::Disabled);
    wait_state(&hub, "fake-2", |s| matches!(s, ConnectionState::Error { .. })).await;
    assert_eq!(hub.specs().len(), 3);

    // Update with a fixed command, enable, restart.
    let mut fixed = hub.spec("fake-2").unwrap();
    fixed.transport = stdio("sh", &["-c", FAKE_SERVER]);
    hub.update(fixed).unwrap();
    wait_state(&hub, "fake-2", |s| *s == ConnectionState::Ready).await;
    hub.restart("fake-2").unwrap();
    wait_state(&hub, "fake-2", |s| *s == ConnectionState::Ready).await;
    hub.enable("fake").unwrap();
    wait_state(&hub, "fake", |s| *s == ConnectionState::Ready).await;
    hub.shutdown().await;
}

/// Answers the handshake and tools/list, then exits at once.
#[cfg(unix)]
const SHORT_LIVED_SERVER: &str = r#"
read l; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"brief","version":"1"}}}'
read l; read l; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}'
"#;

#[cfg(unix)]
#[tokio::test]
async fn server_dying_after_handshake_is_restarted_with_backoff() {
    let events: Events = Arc::default();
    let sink = events.clone();
    let options = HubOptions {
        initial_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(500),
        connect_timeout: Duration::from_secs(10),
        ..Default::default()
    };
    let spec = ConnectionSpec::new("brief", "Brief", stdio("sh", &["-c", SHORT_LIVED_SERVER]));
    let hub = Hub::with_options(vec![spec], Arc::new(move |e| sink.lock().push(e)), options);
    hub.start_all();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let ready = count_state(&events, "brief", &ConnectionState::Ready);
    hub.shutdown().await;
    // 20, 40, 80, … 500 ms between attempts gives about 8 in 2 s; a backoff
    // reset by every handshake restarts it every 20 ms (dozens).
    assert!(ready >= 2, "it reconnects: {ready}");
    assert!(ready <= 12, "a crash loop backs off: {ready} connections in 2 s");
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_client_errors_and_stderr() {
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = ClientOptions {
        on_stderr: Some(Arc::new(move |l: &str| sink.lock().push(l.to_string()))),
        ..Default::default()
    };
    let script = "for i in 1 2 3; do echo line$i >&2; done; exit 7";
    let err = McpClient::connect(&stdio("sh", &["-c", script]), options).await.unwrap_err();
    match &err {
        McpError::Exited { code, stderr_tail } => {
            assert_eq!(*code, Some(7));
            assert_eq!(stderr_tail, &["line1", "line2", "line3"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(err.to_string().contains("exited with code 7: line1 | line2 | line3"), "{err}");
    assert_eq!(lines.lock().len(), 3);

    // A server that never answers: handshake timeout, process killed.
    let options = ClientOptions { connect_timeout: Duration::from_millis(300), ..Default::default() };
    let started = std::time::Instant::now();
    let err = McpClient::connect(&stdio("sh", &["-c", "sleep 30"]), options).await.unwrap_err();
    assert!(matches!(err, McpError::Timeout { .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(5));

    // Bad working directory.
    let spec = TransportSpec::Stdio { command: "sh".into(), args: vec![], env: BTreeMap::new(), cwd: Some("/no/such/dir".into()) };
    assert!(matches!(McpClient::connect(&spec, ClientOptions::default()).await, Err(McpError::Config(_))));

    // Env reaches the process; close kills it promptly.
    let mut env = BTreeMap::new();
    env.insert("GREETING".to_string(), "hello-env".to_string());
    let script = format!("echo $GREETING >&2; {FAKE_SERVER}");
    let spec = TransportSpec::Stdio { command: "sh".into(), args: vec!["-c".into(), script], env, cwd: None };
    let client = McpClient::connect(&spec, ClientOptions::default()).await.unwrap();
    assert_eq!(client.server_info().name, "fake");
    assert_eq!(client.list_tools().await.unwrap().len(), 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(client.stderr_tail()[0], "hello-env");
    let started = std::time::Instant::now();
    client.close().await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(client.is_closed());
    assert!(matches!(client.ping().await, Err(McpError::Closed)));
}
