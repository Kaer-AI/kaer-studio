//! Shared helpers for the server tests: a server on a free port over an
//! isolated engine, and a reqwest client that never follows redirects.
#![allow(dead_code)]

use kaer_engine::{Engine, EngineOptions};
use kaer_server::{serve, RunningServer, ServeOptions};
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::sync::Arc;

/// A running test server. Keep it alive for the test; call `stop` at the end.
pub struct TestServer {
    pub dir: tempfile::TempDir,
    pub engine: Arc<Engine>,
    pub server: RunningServer,
    pub http: reqwest::Client,
    /// The person's `Cookie` header value, obtained through `/auth?code=…`.
    pub person: String,
}

/// Start a server on port 0 with `server.json` on.
pub async fn start() -> TestServer {
    start_with(None).await
}

/// [`start`] with a UI folder.
pub async fn start_with(ui_dir: Option<std::path::PathBuf>) -> TestServer {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = Engine::open(EngineOptions::isolated(dir.path())).expect("engine opens");
    let server = serve(engine.clone(), ServeOptions { port: Some(0), ui_dir, write_server_file: true }).await.expect("server starts");
    let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().expect("client");
    let person = login(&http, &server.auth_url()).await.expect("the launch code signs the person in");
    TestServer { dir, engine, server, http, person }
}

/// Follow an `/auth` URL once; the `kaer_session_<port>=…` pair it sets, if any.
pub async fn login(http: &reqwest::Client, auth_url: &str) -> Option<String> {
    let resp = http.get(auth_url).send().await.expect("request");
    if resp.status().as_u16() != 302 {
        return None;
    }
    let set = resp.headers().get("set-cookie")?.to_str().ok()?;
    set.split(';').next().map(str::to_string)
}

impl TestServer {
    /// Absolute URL for a path.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.server.url(), path)
    }

    /// The person's cookie header value (from the `/auth` launch-code flow).
    pub fn cookie(&self) -> String {
        self.person.clone()
    }

    /// This server's own origin.
    pub fn origin(&self) -> String {
        self.server.url()
    }

    /// The launch key, read back the way the app and `kaer-studio open` find
    /// it: the live server from `server.json`, its key from the config dir.
    pub async fn launch_key(&self) -> String {
        let root = self.engine.workspace().root();
        let live = kaer_server::find_live(root).await.expect("the server is live");
        kaer_server::read_launch_key(self.engine.config().path(), root, &live).expect("the config dir carries the launch key")
    }

    /// This server's session cookie name (`kaer_session_<port>`).
    pub fn cookie_name(&self) -> String {
        kaer_server::cookie_name(self.server.port())
    }

    /// `POST /auth/code` with `key` in the launch-key header.
    pub async fn trade_key(&self, key: &str) -> reqwest::Response {
        self.http.post(self.url("/auth/code")).header(kaer_server::LAUNCH_KEY_HEADER, key).send().await.expect("request")
    }

    /// GET with the bearer token.
    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.http.get(self.url(path)).bearer_auth(self.server.token()).send().await.expect("request")
    }

    /// POST JSON with the bearer token.
    pub async fn post(&self, path: &str, body: &Value) -> reqwest::Response {
        self.http.post(self.url(path)).bearer_auth(self.server.token()).json(body).send().await.expect("request")
    }

    /// POST JSON as the person (cookie + same-origin Origin).
    pub async fn post_person(&self, path: &str, body: &Value) -> reqwest::Response {
        self.http
            .post(self.url(path))
            .header("cookie", self.cookie())
            .header("origin", self.origin())
            .json(body)
            .send()
            .await
            .expect("request")
    }

    /// GET as the person (cookie).
    pub async fn get_person(&self, path: &str) -> reqwest::Response {
        self.http.get(self.url(path)).header("cookie", self.cookie()).send().await.expect("request")
    }

    /// Stop the server and the engine.
    pub async fn stop(self) {
        self.server.shutdown().await;
        self.engine.shutdown().await;
    }
}

/// Status + JSON body.
pub async fn json(resp: reqwest::Response) -> (u16, HeaderMap, Value) {
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let text = resp.text().await.expect("body");
    let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, headers, v)
}
