//! `/mcp` — MCP Streamable HTTP (plain JSON responses) over the process's one
//! engine MCP server. `X-Kaer-Agent` names the agent; `Mcp-Session-Id` keys it.

use crate::api::CALL_LIMIT;
use crate::reply;
use crate::state::Shared;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// `POST`/`DELETE` (and `GET` → 405) `/mcp`.
pub(crate) async fn handle(State(s): State<Arc<Shared>>, method: Method, headers: HeaderMap, body: Body) -> Response {
    let bytes = match reply::read_body(&headers, body, CALL_LIMIT).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let rep = s.mcp.handle_http(method.as_str(), &headers, &bytes).await;
    let status = StatusCode::from_u16(rep.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut resp = (status, rep.body).into_response();
    let h = resp.headers_mut();
    for (k, v) in &rep.headers {
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            h.insert(name, value);
        }
    }
    resp
}
