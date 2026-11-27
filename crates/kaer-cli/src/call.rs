//! `call`, `render`, `export`: one tool call through the live server (bearer →
//! a script caller named "CLI") or an in-process engine with a `Cli` caller.
//! Text goes to stdout (errors to stderr, exit 1); images are written to files.

use crate::common::{absolute, ext_for, http_client, now_ms, Ctx};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use kaer_engine::{CallerKind, ToolOutput};
use kaer_store::ServerInfo;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tokio::io::AsyncReadExt;

/// Where returned images go.
#[derive(Clone, Debug, Default)]
pub struct ImageDest {
    /// Folder (default: `<temp>/kaer-studio`).
    pub dir: Option<PathBuf>,
    /// Exact file for the first image (`render --out`).
    pub file: Option<PathBuf>,
}

/// One tool call's result, from either path.
#[derive(Debug, Default)]
pub struct CallResult {
    pub ok: bool,
    pub text: String,
    pub data: Value,
    pub images: Vec<(String, Vec<u8>)>,
    pub error: Value,
}

impl CallResult {
    fn from_output(out: &ToolOutput) -> CallResult {
        let http = out.to_http_json();
        CallResult {
            ok: !out.is_error(),
            text: out.text.clone(),
            data: out.data.clone(),
            images: out.images.iter().map(|i| (i.mime.clone(), i.bytes.clone())).collect(),
            error: http["error"].clone(),
        }
    }

    fn from_http(body: &Value) -> CallResult {
        let images = body["images"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| {
                        let mime = i["mime"].as_str().unwrap_or("image/png").to_string();
                        let bytes = base64::engine::general_purpose::STANDARD.decode(i["data"].as_str()?).ok()?;
                        Some((mime, bytes))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let error = body["error"].clone();
        let ok = body["ok"].as_bool().unwrap_or(error.is_null());
        let text = match body["text"].as_str() {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => error_line(&error),
        };
        CallResult { ok, text, data: body["data"].clone(), images, error }
    }
}

/// `code at where: message — hint: …` from an error object.
fn error_line(e: &Value) -> String {
    let mut s = e["code"].as_str().unwrap_or("internal").to_string();
    if let Some(at) = e["at"].as_str() {
        s.push_str(" at ");
        s.push_str(at);
    }
    s.push_str(": ");
    s.push_str(e["message"].as_str().unwrap_or("request failed"));
    if let Some(h) = e["hint"].as_str() {
        s.push_str(" — hint: ");
        s.push_str(h);
    }
    s
}

/// Parse the `call` argument: JSON object text, `-` (stdin) or nothing (`{}`).
pub async fn read_args(raw: Option<&str>) -> Result<Map<String, Value>> {
    let text = match raw {
        None => return Ok(Map::new()),
        Some("-") => {
            let mut s = String::new();
            tokio::io::stdin().read_to_string(&mut s).await.context("could not read the arguments from stdin")?;
            s
        }
        Some(s) => s.to_string(),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => bail!("arguments must be a JSON object, e.g. '{{\"action\":\"list\"}}'"),
        Err(e) => bail!("arguments are not valid JSON ({e}); pass a JSON object, e.g. '{{\"action\":\"list\"}}'"),
    }
}

/// Run one tool call and print it. Exit 1 on tool errors.
pub async fn run(ctx: &Ctx, tool: &str, args: Map<String, Value>, json_out: bool, dest: &ImageDest) -> Result<ExitCode> {
    if tool.is_empty() || !tool.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        bail!("\"{tool}\" is not a tool name; tools: {}", kaer_engine::catalog::TOOL_NAMES.join(", "));
    }
    let result = match ctx.live().await {
        Some(info) => call_live(&info, tool, Value::Object(args)).await?,
        None => call_in_process(ctx, tool, args).await?,
    };
    let paths = save_images(&result.images, dest, tool)?;
    if json_out {
        let images: Vec<Value> =
            result.images.iter().zip(&paths).map(|((mime, _), p)| json!({ "mime": mime, "path": p.display().to_string() })).collect();
        let out = json!({ "ok": result.ok, "text": result.text, "data": result.data, "images": images, "error": result.error });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else if result.ok {
        if !result.text.is_empty() {
            println!("{}", result.text);
        }
        for p in &paths {
            println!("image: {}", p.display());
        }
    } else {
        eprintln!("{}", result.text);
    }
    Ok(if result.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

async fn call_live(info: &ServerInfo, tool: &str, args: Value) -> Result<CallResult> {
    let url = format!("http://127.0.0.1:{}/api/call/{tool}", info.port);
    let resp = http_client()?
        .post(&url)
        .bearer_auth(&info.token)
        .json(&args)
        .send()
        .await
        .with_context(|| format!("could not reach the running Kaer Studio at 127.0.0.1:{}", info.port))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() && body["error"].is_null() {
        return Err(anyhow!("the running Kaer Studio answered HTTP {status}"));
    }
    Ok(CallResult::from_http(&body))
}

async fn call_in_process(ctx: &Ctx, tool: &str, mut args: Map<String, Value>) -> Result<CallResult> {
    // A one-shot process cannot keep a background export alive: wait for it.
    if tool == "export" && !args.contains_key("wait") {
        args.insert("wait".into(), json!(3600));
    }
    let engine = ctx.open_engine(tool == "ext")?;
    if tool == "ext" {
        engine.start().await;
    }
    let caller = engine.open_session("CLI", CallerKind::Cli, None);
    let out = engine.call(&caller, tool, Value::Object(args)).await;
    engine.end_session(&caller.session);
    engine.shutdown().await;
    Ok(CallResult::from_output(&out))
}

fn save_images(images: &[(String, Vec<u8>)], dest: &ImageDest, tool: &str) -> Result<Vec<PathBuf>> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let dir = match (&dest.file, &dest.dir) {
        (Some(f), _) => absolute(f).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")),
        (None, Some(d)) => absolute(d),
        (None, None) => std::env::temp_dir().join("kaer-studio"),
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let stamp = now_ms();
    let mut paths = Vec::new();
    for (i, (mime, bytes)) in images.iter().enumerate() {
        let path = match (&dest.file, i) {
            (Some(f), 0) => absolute(f),
            (Some(f), n) => {
                let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("render");
                dir.join(format!("{stem}-{n}.{}", ext_for(mime)))
            }
            (None, n) => dir.join(format!("{tool}-{stamp}-{n}.{}", ext_for(mime))),
        };
        std::fs::write(&path, bytes).with_context(|| format!("could not write {}", path.display()))?;
        paths.push(path);
    }
    Ok(paths)
}

/// `render [SCENE] [--frame] [--size] [--out FILE]` → `render {scene, frame, size}`.
pub async fn render(ctx: &Ctx, scene: Option<String>, project: Option<String>, frame: Option<u32>, size: Option<u32>, out: Option<PathBuf>) -> Result<ExitCode> {
    let mut args = Map::new();
    put(&mut args, "project", project.map(Value::from));
    put(&mut args, "scene", scene.map(Value::from));
    put(&mut args, "frame", frame.map(Value::from));
    put(&mut args, "size", size.map(Value::from));
    run(ctx, "render", args, false, &ImageDest { dir: None, file: out }).await
}

/// `export KIND [--scene] [--out] [--wait [SECS]]` → `export {kind, scene, out, wait}`.
pub async fn export(ctx: &Ctx, kind: String, scene: Option<String>, project: Option<String>, out: Option<PathBuf>, wait: Option<u64>) -> Result<ExitCode> {
    let mut args = Map::new();
    args.insert("kind".into(), Value::from(kind));
    put(&mut args, "project", project.map(Value::from));
    put(&mut args, "scene", scene.map(Value::from));
    put(&mut args, "out", out.map(|p| Value::from(absolute(&p).display().to_string())));
    put(&mut args, "wait", wait.map(Value::from));
    run(ctx, "export", args, false, &ImageDest::default()).await
}

/// Insert `key` when `value` is set.
pub fn put(args: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(v) = value {
        args.insert(key.to_string(), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn args_parsing() {
        assert!(read_args(None).await.unwrap().is_empty());
        assert_eq!(read_args(Some("{\"a\":1}")).await.unwrap()["a"], 1);
        assert!(read_args(Some("[1]")).await.is_err());
        assert!(read_args(Some("{nope")).await.is_err());
        assert!(read_args(Some("  ")).await.unwrap().is_empty());
    }

    #[test]
    fn http_results() {
        let ok = CallResult::from_http(&json!({"ok": true, "text": "done", "data": {"x": 1}, "images": [{"mime": "image/png", "data": "AQID"}], "error": null}));
        assert!(ok.ok);
        assert_eq!(ok.images[0].1, vec![1, 2, 3]);
        let err = CallResult::from_http(&json!({"ok": false, "error": {"code": "denied", "message": "no", "hint": "ask"}}));
        assert!(!err.ok);
        assert_eq!(err.text, "denied: no — hint: ask");
    }

    #[test]
    fn image_files() {
        let dir = tempfile::tempdir().unwrap();
        let imgs = vec![("image/png".to_string(), vec![1u8]), ("image/jpeg".to_string(), vec![2u8])];
        let exact = dir.path().join("shot.png");
        let paths = save_images(&imgs, &ImageDest { dir: None, file: Some(exact.clone()) }, "render").unwrap();
        assert_eq!(paths[0], exact);
        assert_eq!(paths[1], dir.path().join("shot-1.jpg"));
        let paths = save_images(&imgs, &ImageDest { dir: Some(dir.path().to_path_buf()), file: None }, "render").unwrap();
        assert!(paths[0].file_name().unwrap().to_str().unwrap().starts_with("render-"));
        assert!(paths.iter().all(|p| p.is_file()));
    }
}
