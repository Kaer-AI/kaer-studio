//! `/mcp`: initialize → tools/list (17 tools) → tools/call guide with the
//! session header → DELETE; agents show up in presence.

mod common;

use common::*;
use serde_json::{json, Value};

async fn rpc(t: &TestServer, session: Option<&str>, body: &Value) -> (u16, reqwest::header::HeaderMap, Value) {
    let mut req = t
        .http
        .post(t.url("/mcp"))
        .bearer_auth(t.server.token())
        .header("accept", "application/json, text/event-stream")
        .header("x-kaer-agent", "test-agent")
        .json(body);
    if let Some(id) = session {
        req = req.header("mcp-session-id", id);
    }
    json(req.send().await.expect("mcp request")).await
}

#[tokio::test]
async fn mcp_session_lifecycle() {
    let t = start().await;
    let init = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test-client", "version": "1.0"}}
    });
    let (status, headers, body) = rpc(&t, None, &init).await;
    assert_eq!(status, 200, "{body}");
    let session = headers["mcp-session-id"].to_str().unwrap().to_string();
    assert_eq!(session.len(), 32);
    assert_eq!(body["result"]["serverInfo"]["name"], "kaer-studio");
    assert!(body["result"]["instructions"].as_str().unwrap().contains("Kaer Studio"));

    let (status, _, _) = rpc(&t, Some(&session), &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(status, 202);

    let (status, _, body) = rpc(&t, Some(&session), &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
    assert_eq!(status, 200);
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 17);
    assert!(tools.iter().any(|t| t["name"] == "guide"));
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));

    let call = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "guide", "arguments": {}}});
    let (status, _, body) = rpc(&t, Some(&session), &call).await;
    assert_eq!(status, 200);
    assert_ne!(body["result"]["isError"], true, "{body}");
    assert!(!body["result"]["content"][0]["text"].as_str().unwrap().is_empty());

    // The agent is in presence, named by X-Kaer-Agent.
    let (_, _, state) = json(t.get("/api/state").await).await;
    let agent = state["sessions"].as_array().unwrap().iter().find(|s| s["kind"] == "agent").cloned().expect("agent session");
    assert_eq!(agent["name"], "Test Agent");

    // Without the session header → 400; unknown session → 404.
    let (status, _, _) = rpc(&t, None, &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})).await;
    assert_eq!(status, 400);
    let (status, _, _) = rpc(&t, Some("0123456789abcdef0123456789abcdef"), &json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list"})).await;
    assert_eq!(status, 404);

    // DELETE ends it; the agent leaves.
    let resp = t.http.delete(t.url("/mcp")).bearer_auth(t.server.token()).header("mcp-session-id", &session).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let resp = t.http.delete(t.url("/mcp")).bearer_auth(t.server.token()).header("mcp-session-id", &session).send().await.unwrap();
    assert_eq!(resp.status(), 404);
    let (_, _, state) = json(t.get("/api/state").await).await;
    let live_agents = state["sessions"].as_array().unwrap().iter().filter(|s| s["kind"] == "agent" && s["state"] != "left").count();
    assert_eq!(live_agents, 0, "{state}");
    t.stop().await;
}

#[tokio::test]
async fn mcp_needs_the_token_and_post() {
    let t = start().await;
    let resp = t.http.post(t.url("/mcp")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    let resp = t.http.get(t.url("/mcp")).bearer_auth(t.server.token()).send().await.unwrap();
    assert_eq!(resp.status(), 405);
    let resp = t.http.post(t.url("/mcp")).bearer_auth(t.server.token()).body("{oops").send().await.unwrap();
    assert_eq!(resp.status(), 400);
    t.stop().await;
}

#[tokio::test]
async fn shutdown_ends_mcp_sessions() {
    let t = start().await;
    let init = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "c", "version": "1"}}
    });
    let (_, headers, _) = rpc(&t, None, &init).await;
    let session = headers["mcp-session-id"].to_str().unwrap().to_string();
    let (status, _, _) = rpc(&t, Some(&session), &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(status, 202);
    let engine = t.engine.clone();
    let agent_live = |e: &kaer_engine::Engine| {
        e.sessions().list().iter().any(|s| s.kind == kaer_engine::CallerKind::Agent && s.state != kaer_engine::SessionState::Left)
    };
    assert!(agent_live(&engine));
    t.server.shutdown().await;
    assert!(!agent_live(&engine), "shutdown ends MCP sessions");
    engine.shutdown().await;
}
