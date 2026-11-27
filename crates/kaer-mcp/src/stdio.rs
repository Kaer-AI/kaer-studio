//! stdio server transport: newline-delimited JSON-RPC on a reader/writer pair.

use crate::http::random_hex_id;
use crate::protocol::{JsonRpcError, JsonRpcResponse};
use crate::server::{McpServer, Session};
use serde_json::Value;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Maximum accepted line length (64 MiB) — large enough for base64 images.
pub const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

/// Serves one MCP session over a byte stream (stdin/stdout in `kaer-studio
/// mcp`). One JSON message (or batch) per line. Requests are handled
/// concurrently; responses and notifications go out through one writer task,
/// one JSON value per line — nothing else is ever written. Returns after EOF
/// once every in-flight request has been answered, or when the writer fails.
pub async fn serve_stdio<R, W>(server: Arc<McpServer>, reader: R, writer: W) -> std::io::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel::<Value>();
    let session = Session::new(random_hex_id(), None, Some(tx.clone()));
    let stop = CancellationToken::new();
    let writer_task = tokio::spawn(write_loop(writer, rx, stop.clone()));
    let read_result = read_loop(&server, &session, reader, &tx).await;
    drop(tx);
    server.end_session(&session);
    drop(session);
    stop.cancel();
    let write_result = writer_task.await.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    read_result.and(write_result)
}

async fn read_loop<R>(
    server: &Arc<McpServer>,
    session: &Arc<Session>,
    reader: R,
    tx: &mpsc::UnboundedSender<Value>,
) -> std::io::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut tasks = JoinSet::new();
    let mut buf = Vec::with_capacity(4096);
    let result = loop {
        buf.clear();
        let n = match read_line_limited(&mut reader, &mut buf).await {
            Ok(n) => n,
            Err(e) => break Err(e),
        };
        if n == 0 {
            break Ok(());
        }
        // Reap finished tasks so the set does not grow without bound.
        while tasks.try_join_next().is_some() {}
        if tx.is_closed() {
            break Ok(()); // writer is gone (stdout closed)
        }
        let line = trim_line(&buf);
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(e) => {
                let err = JsonRpcResponse::failure(None, JsonRpcError::parse_error(format!("Parse error: {e}")));
                let _ = tx.send(err.to_value());
                continue;
            }
        };
        let server = server.clone();
        let session = session.clone();
        let tx = tx.clone();
        tasks.spawn(async move {
            if let Some(reply) = server.handle(&session, msg).await {
                let _ = tx.send(reply);
            }
        });
    };
    while tasks.join_next().await.is_some() {}
    result
}

/// Reads one line (without limit violations) into `buf`. Returns bytes read;
/// 0 at EOF. Over-long lines are an error.
pub(crate) async fn read_line_limited<R: AsyncRead + Unpin>(reader: &mut BufReader<R>, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut total = 0;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(total);
        }
        let (chunk, done) = match available.iter().position(|b| *b == b'\n') {
            Some(i) => (&available[..=i], true),
            None => (available, false),
        };
        let len = chunk.len();
        if buf.len() + len > MAX_LINE_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "message line too long"));
        }
        buf.extend_from_slice(chunk);
        reader.consume(len);
        total += len;
        if done {
            return Ok(total);
        }
    }
}

fn trim_line(buf: &[u8]) -> &[u8] {
    let start = buf.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(buf.len());
    let end = buf.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |i| i + 1);
    &buf[start..end.max(start)]
}

/// Writes each value as one JSON line until the channel closes or `stop`
/// fires (then whatever is already queued is still written).
pub(crate) async fn write_loop<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut rx: mpsc::UnboundedReceiver<Value>,
    stop: CancellationToken,
) -> std::io::Result<()> {
    loop {
        let first = tokio::select! {
            biased;
            v = rx.recv() => v,
            _ = stop.cancelled() => rx.try_recv().ok(),
        };
        let v = match first {
            Some(v) => v,
            None => break,
        };
        write_value(&mut writer, &v).await?;
        while let Ok(v) = rx.try_recv() {
            write_value(&mut writer, &v).await?;
        }
        writer.flush().await?;
    }
    writer.flush().await?;
    let _ = writer.shutdown().await;
    Ok(())
}

async fn write_value<W: AsyncWrite + Unpin>(writer: &mut W, v: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line).await
}
