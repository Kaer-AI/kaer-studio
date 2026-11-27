//! `ext`: the person's external MCP servers (add / import / remove, redacted
//! snapshots, error states) and agent calls against an in-process server.

mod common;
mod ext_support;

use common::*;
use ext_support::*;
use kaer_engine::{Caller, CallerKind, Engine, EngineOptions};
use serde_json::{json, Value};

fn file_json(dir: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(dir.join("config/connections.json")).expect("connections.json");
    serde_json::from_str(&text).expect("valid json")
}

fn ids_in_file(dir: &std::path::Path) -> Vec<String> {
    let v = file_json(dir);
    let list = v["connections"].as_array().cloned().or_else(|| v.as_array().cloned()).unwrap_or_default();
    list.iter().filter_map(|c| c["id"].as_str().map(str::to_string)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn add_import_remove_round_trip_with_redaction() {
    let (dir, e) = engine();
    let mut rx = e.events().subscribe();
    // Disabled so nothing is spawned or dialled.
    let out = person(
        &e,
        "ext",
        json!({"action": "add", "name": "Image Gen", "command": "img-gen-server", "args": ["--fast"], "env": {"API_KEY": "sk-test-123"}, "enabled": false}),
    )
    .await;
    assert!(out.text.starts_with("added image-gen · disabled"), "{}", out.text);
    let row = &out.data["connection"];
    assert_eq!(row["id"], "image-gen");
    assert_eq!(row["transport"], "stdio");
    assert_eq!(row["command"], "img-gen-server");
    assert_eq!(row["env"]["API_KEY"], "***", "env values are redacted: {row}");
    assert_eq!(row["enabled"], false);
    assert_eq!(row["trusted"], false);

    let out = person(
        &e,
        "ext",
        json!({"action": "import", "json": {"mcpServers": {
            "refs": {"url": "http://127.0.0.1:9/mcp?api_key=abc123", "headers": {"Authorization": "Bearer tok-456"}, "disabled": true},
            "Image Gen": {"command": "other", "disabled": true}
        }}}),
    )
    .await;
    let ids: Vec<String> = out.data["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(ids.len(), 2, "{}", out.text);
    assert!(ids.contains(&"refs".to_string()), "{ids:?}");
    assert!(ids.iter().any(|i| i.starts_with("image-gen") && i != "image-gen"), "ids are made unique: {ids:?}");

    // The snapshot never shows secrets; the private file keeps them.
    let state = serde_json::to_string(&e.state().unwrap()["connections"]).unwrap();
    for secret in ["sk-test-123", "abc123", "tok-456"] {
        assert!(!state.contains(secret), "{secret} leaked into the snapshot: {state}");
    }
    let refs = connection_row(&e, "refs").unwrap();
    assert_eq!(refs["transport"], "http");
    assert_eq!(refs["headers"]["Authorization"], "***");
    let raw = std::fs::read_to_string(dir.path().join("config/connections.json")).unwrap();
    assert!(raw.contains("sk-test-123") && raw.contains("tok-456"), "secrets are stored");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("config/connections.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "connections.json is private");
    }
    let mut on_disk = ids_in_file(dir.path());
    on_disk.sort();
    assert_eq!(on_disk.len(), 3, "{on_disk:?}");

    // update with the redacted value keeps the stored secret
    person(&e, "ext", json!({"action": "update", "id": "image-gen", "env": {"API_KEY": "***", "MODE": "fast"}})).await;
    let raw = std::fs::read_to_string(dir.path().join("config/connections.json")).unwrap();
    assert!(raw.contains("sk-test-123") && raw.contains("\"MODE\""), "{raw}");

    // remove
    let out = person(&e, "ext", json!({"action": "remove", "id": "refs"})).await;
    assert_eq!(out.text, "removed refs");
    assert!(connection_row(&e, "refs").is_none());
    assert!(!ids_in_file(dir.path()).contains(&"refs".to_string()));
    let unknown = e.call(&Caller::person(), "ext", json!({"action": "remove", "id": "refz"})).await;
    assert!(unknown.is_error());
    assert!(unknown.text.contains("refs") || unknown.text.contains("image-gen"), "did-you-mean: {}", unknown.text);

    // A new engine on the same folders reads them back.
    drop(e);
    let again = Engine::open(EngineOptions::isolated(dir.path())).expect("reopen");
    let state = again.state().unwrap();
    let mut ids: Vec<String> = state["connections"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
    ids.sort();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert!(ids.contains(&"image-gen".to_string()));

    // Connection events were announced.
    let mut seen = 0;
    while let Ok(ev) = rx.try_recv() {
        if serde_json::to_value(&ev).unwrap()["type"] == "connections" {
            seen += 1;
        }
    }
    assert!(seen >= 3, "connections events: {seen}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_command_is_an_error_state_not_a_hang() {
    let (_d, e) = engine();
    person(&e, "ext", json!({"action": "add", "name": "Ghost", "command": "kaer-no-such-program-4242"})).await;
    let row = wait_state(&e, "ghost", "error", 20).await;
    assert!(row["error"].as_str().map(|m| !m.is_empty()).unwrap_or(false), "{row}");
    // Agents see the state and get a clear error when they try it.
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let out = e.call(&agent, "ext", json!({"action": "servers"})).await;
    assert!(out.text.contains("ghost error"), "{}", out.text);
    let out = e.call(&agent, "ext", json!({"action": "tools", "server": "ghost"})).await;
    assert!(out.is_error(), "{}", out.text);
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("server"));
    // The log action returns the stderr tail (maybe empty) without failing.
    person(&e, "ext", json!({"action": "log", "id": "ghost"})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn management_is_person_only() {
    let (_d, e) = engine();
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    for args in [
        json!({"action": "add", "name": "x", "command": "y"}),
        json!({"action": "remove", "id": "x"}),
        json!({"action": "trust", "id": "x"}),
        json!({"action": "import", "json": "{}"}),
        json!({"action": "log", "id": "x"}),
    ] {
        let out = e.call(&agent, "ext", args.clone()).await;
        assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{args}: {}", out.text);
    }
    let out = e.call(&agent, "ext", json!({"action": "servers"})).await;
    assert!(!out.is_error());
    assert!(out.text.starts_with("no external servers connected"), "{}", out.text);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_list_describe_and_call_external_tools() {
    let (_d, e) = engine();
    let server = serve().await;
    let id = connect(&e, &server, "Test Tools", false).await;
    assert_eq!(id, "test-tools");
    let agent = e.open_session("claude-code", CallerKind::Agent, None);

    let out = e.call(&agent, "ext", json!({"action": "servers"})).await;
    assert!(out.text.starts_with("1 server · 1 ready\n"), "{}", out.text);
    assert!(out.text.contains("test-tools ready · 3 tools"), "{}", out.text);
    // Agents get state and counts only: no command line, args, env, url or headers.
    let row = &out.data["servers"][0];
    assert_eq!(row["id"], "test-tools");
    assert_eq!(row["tools"], 3);
    for hidden in ["command", "args", "env", "cwd", "url", "headers", "summary"] {
        assert!(row.get(hidden).is_none(), "{hidden} leaked to an agent: {row}");
    }
    let full = person(&e, "ext", json!({"action": "servers"})).await;
    assert!(full.data["servers"][0].get("summary").is_some(), "{}", full.data);

    let out = e.call(&agent, "ext", json!({"action": "tools"})).await;
    assert!(out.text.starts_with("3 tools on 1 server"), "{}", out.text);
    assert!(out.text.contains("test-tools says: Test server"), "{}", out.text);
    assert!(out.text.contains("- test-tools/echo — Echo the text back"), "{}", out.text);

    let out = e.call(&agent, "ext", json!({"action": "describe", "server": "test-tools", "tool": "echo"})).await;
    assert!(out.text.starts_with("test-tools/echo — Echo the text back"), "{}", out.text);
    assert!(out.text.contains("text string (required)"), "{}", out.text);
    assert_eq!(out.data["input_schema"]["required"], json!(["text"]));
    let typo = e.call(&agent, "ext", json!({"action": "describe", "server": "test-tools", "tool": "ecko"})).await;
    assert!(typo.is_error() && typo.text.contains("echo"), "{}", typo.text);

    let out = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "echo", "args": {"text": "hi"}})).await;
    assert!(!out.is_error(), "{}", out.text);
    // results name the connection by its display name
    assert!(out.text.starts_with("Test Tools/echo ok"), "{}", out.text);
    assert!(out.text.contains("echo: hi"), "{}", out.text);

    // Arguments are checked against the tool's schema first.
    let bad = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "echo", "args": {"text": 5}})).await;
    assert!(bad.is_error());
    assert_eq!(bad.error.as_ref().unwrap().at.as_deref(), Some("args.text"), "{}", bad.text);

    // Tool failures come back as errors with the server's message.
    let fail = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "fail"})).await;
    assert!(fail.is_error());
    assert!(fail.text.contains("Test Tools/fail failed: boom"), "{}", fail.text);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn servers_resolve_by_name_and_results_use_it() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Names", vec![still("bg-01", 64, 64)]);
    let server = serve().await;
    let id = connect(&e, &server, "Test Tools", false).await;
    // the person renames it; the id stays
    person(&e, "ext", json!({"action": "update", "id": id, "name": "textures"})).await;
    wait_state(&e, &id, "ready", 20).await;
    let agent = e.open_session("claude-code", CallerKind::Agent, None);

    let out = e.call(&agent, "ext", json!({"action": "servers"})).await;
    assert!(out.text.starts_with("1 server · 1 ready\ntest-tools \"textures\" ready · 3 tools\n"), "{}", out.text);
    for key in ["textures", "TEXTURES", "test-tools"] {
        let out = e.call(&agent, "ext", json!({"action": "tools", "server": key})).await;
        assert!(out.text.starts_with("3 tools on 1 server\n"), "{key}: {}", out.text);
    }
    let out = e.call(&agent, "ext", json!({"action": "call", "server": "textures", "tool": "echo", "args": {"text": "hi"}})).await;
    assert!(out.text.starts_with("textures/echo ok"), "{}", out.text);
    assert_eq!(out.data["server"], "test-tools");
    // the history (activity feed) names it too
    let out = e.call(&agent, "ext", json!({"action": "call", "server": "Textures", "tool": "pixel", "project": slug, "place": {"scene": "bg-01"}})).await;
    assert!(!out.is_error(), "{}", out.text);
    let h = person(&e, "history", json!({"action": "list", "project": slug, "scene": "bg-01"})).await;
    assert_eq!(h.data["changes"][0]["summary"], "placed 1 image from textures/pixel");
    // an unknown server lists ids with names
    let bad = e.call(&agent, "ext", json!({"action": "tools", "server": "texturez"})).await;
    let err = bad.error.as_ref().expect("an error");
    assert_eq!((err.code.as_str(), err.at.as_deref()), ("not_found", Some("server")));
    let hint = err.hint.clone().unwrap_or_default();
    assert!(hint.contains("did you mean \"textures\" (id test-tools)?") && hint.contains("servers: test-tools \"textures\""), "{hint}");
    // the person may name it too, and trust reaches the same connection
    person(&e, "ext", json!({"action": "trust", "id": "textures"})).await;
    assert_eq!(connection_row(&e, &id).unwrap()["trusted"], true);

    // an id beats a name; a name two connections share is ambiguous
    person(&e, "ext", json!({"action": "add", "name": "Textures", "command": "kaer-no-such-program-4242", "enabled": false})).await;
    let out = e.call(&agent, "ext", json!({"action": "tools", "server": "textures"})).await;
    assert!(out.is_error(), "\"textures\" is now the new connection's id: {}", out.text);
    let out = e.call(&agent, "ext", json!({"action": "tools", "server": "TEXTURES"})).await;
    let err = out.error.as_ref().expect("ambiguous");
    assert!(err.message.contains("2 servers are named \"TEXTURES\""), "{}", out.text);
    assert!(err.hint.as_deref().unwrap_or_default().contains("test-tools \"textures\", textures"), "{:?}", err.hint);
    // with its name shared, results fall back to the id
    let out = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "echo", "args": {"text": "hi"}})).await;
    assert!(out.text.starts_with("test-tools/echo ok"), "{}", out.text);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn images_become_assets_and_can_be_placed() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    let server = serve().await;
    connect(&e, &server, "Test Tools", true).await;
    let agent = e.open_session("claude-code", CallerKind::Agent, None);

    // Without place: saved as an asset, shown small to the model.
    let out = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "pixel", "args": {"size": 16}, "project": slug})).await;
    assert!(!out.is_error(), "{}", out.text);
    assert!(out.text.contains("1 image → asset "), "{}", out.text);
    let assets = out.data["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["width"], 16);
    assert_eq!(out.images.len(), 1, "the model sees the image");
    assert!(out.data["placed"].is_null());

    // With place: one commit with an image node, centred and sized by w.
    let before = scene(&e, &slug, "bg-01").rev;
    let out = e
        .call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "pixel", "args": {"size": 32}, "project": slug, "place": {"scene": "bg-01", "w": 100}}))
        .await;
    assert!(!out.is_error(), "{}", out.text);
    assert!(out.text.starts_with(&format!("rev {}", before + 1)), "{}", out.text);
    let placed = &out.data["placed"];
    assert_eq!(placed["scene"], "bg-01");
    let node_id = placed["nodes"][0].as_str().unwrap().to_string();
    let s = scene(&e, &slug, "bg-01");
    assert_eq!(s.rev, before + 1);
    let node = s.nodes.values().map(|n| serde_json::to_value(n).unwrap()).find(|n| n["id"] == json!(node_id)).expect("placed node");
    assert_eq!(node["type"], "image", "{node}");
    assert_eq!(node["w"].as_f64(), Some(100.0), "{node}");
    assert_eq!(node["h"].as_f64(), Some(100.0), "{node}");
    assert_eq!(node["x"].as_f64(), Some(270.0), "centred: {node}");
    assert_eq!(node["y"].as_f64(), Some(130.0), "centred: {node}");

    let bad = e.call(&agent, "ext", json!({"action": "call", "server": "test-tools", "tool": "pixel", "project": slug, "place": {"scene": "nope"}})).await;
    assert!(bad.is_error());
    assert!(bad.error.as_ref().unwrap().at.as_deref().unwrap_or("").starts_with("place"), "{}", bad.text);
}
