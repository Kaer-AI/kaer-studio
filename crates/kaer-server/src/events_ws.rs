//! `/events` — the WebSocket event stream: `hello`, then every engine event as
//! one JSON text message; `resync` after a broadcast lag; ping every 20 s;
//! closed on shutdown.

use crate::reply;
use crate::state::Shared;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use kaer_core::KaerError;
use kaer_engine::Event;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// Keep-alive ping interval.
const PING_EVERY: Duration = Duration::from_secs(20);

/// `GET /events` (WebSocket upgrade).
pub(crate) async fn handle(State(s): State<Arc<Shared>>, ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>) -> Response {
    match ws {
        Ok(ws) => ws.on_upgrade(move |socket| stream(s, socket)),
        Err(e) => reply::error_with(
            StatusCode::BAD_REQUEST,
            KaerError::invalid(format!("/events is a WebSocket: {e}")).with_hint("connect with ws://127.0.0.1:<port>/events?token=…"),
        ),
    }
}

async fn stream(s: Arc<Shared>, mut socket: WebSocket) {
    // Subscribe before saying hello so nothing between the two is missed.
    let mut rx = s.engine.events().subscribe();
    let hello = Event::Hello { version: s.engine.version().to_string(), session: kaer_engine::PERSON_SESSION.to_string() };
    if socket.send(Message::Text(hello.to_json().into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING_EVERY, PING_EVERY);
    loop {
        tokio::select! {
            _ = s.stop.cancelled() => {
                let frame = CloseFrame { code: 1001, reason: "server shutting down".into() };
                let _ = socket.send(Message::Close(Some(frame))).await;
                break;
            }
            ev = rx.recv() => {
                let text = match ev {
                    Ok(ev) => ev.to_json(),
                    Err(RecvError::Lagged(n)) => {
                        tracing::debug!(missed = n, "event listener lagged; sending resync");
                        Event::Resync {}.to_json()
                    }
                    Err(RecvError::Closed) => break,
                };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            _ = ping.tick() => {
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => match msg {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                // Pongs and client messages are ignored (the stream is one-way).
                Some(Ok(_)) => {}
            },
        }
    }
}
