//! `/events`: hello first, engine events after a call, auth, close on shutdown.

mod common;

use common::*;
use futures::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn connect(t: &TestServer, query: &str) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let stream = tokio::net::TcpStream::connect(t.server.addr()).await.expect("tcp");
    let url = format!("ws://127.0.0.1:{}/events{query}", t.server.port());
    tokio_tungstenite::client_async(url, stream).await.map(|(ws, _)| ws)
}

/// Next JSON text message (skipping pings), within 5 s.
async fn next_json(ws: &mut Ws) -> Option<Value> {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.ok()??.ok()?;
        match msg {
            Message::Text(text) => return serde_json::from_str(text.as_str()).ok(),
            Message::Close(_) => return None,
            _ => continue,
        }
    }
}

#[tokio::test]
async fn hello_then_events() {
    let t = start().await;
    let mut ws = connect(&t, &format!("?token={}", t.server.token())).await.expect("ws connects with ?token=");
    let hello = next_json(&mut ws).await.expect("hello");
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["session"], "person");
    assert_eq!(hello["version"], t.engine.version());

    let resp = t
        .http
        .post(t.url("/api/call/guide"))
        .bearer_auth(t.server.token())
        .header("x-kaer-agent", "ws-test")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let ev = next_json(&mut ws).await.expect("an event after the call");
    assert_eq!(ev["type"], "session", "{ev}");
    assert_eq!(ev["name"], "Ws Test");
    assert_eq!(ev["kind"], "cli");

    // Events emitted by the engine reach the socket as-is.
    t.engine.emit(kaer_engine::Event::ProjectsChanged {});
    let mut saw = false;
    for _ in 0..5 {
        match next_json(&mut ws).await {
            Some(v) if v["type"] == "projects.changed" => {
                saw = true;
                break;
            }
            Some(_) => continue,
            None => break,
        }
    }
    assert!(saw, "projects.changed reached the socket");

    // Shutdown closes the socket.
    t.server.shutdown().await;
    let end = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert!(end.is_ok(), "socket closed on shutdown");
    t.engine.shutdown().await;
}

#[tokio::test]
async fn events_need_auth() {
    let t = start().await;
    assert!(connect(&t, "").await.is_err(), "no token → refused");
    assert!(connect(&t, "?token=wrong").await.is_err());
    // The cookie works too (the app on its own origin).
    let stream = tokio::net::TcpStream::connect(t.server.addr()).await.unwrap();
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://127.0.0.1:{}/events",
        t.server.port()
    ))
    .unwrap();
    req.headers_mut().insert("cookie", t.cookie().parse().unwrap());
    req.headers_mut().insert("origin", t.origin().parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::client_async(req, stream).await.expect("cookie auth");
    assert_eq!(next_json(&mut ws).await.unwrap()["type"], "hello");
    // A foreign page cannot open it, even with a token.
    let stream = tokio::net::TcpStream::connect(t.server.addr()).await.unwrap();
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://127.0.0.1:{}/events?token={}",
        t.server.port(),
        t.server.token()
    ))
    .unwrap();
    req.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
    assert!(tokio_tungstenite::client_async(req, stream).await.is_err());
    t.stop().await;
}
