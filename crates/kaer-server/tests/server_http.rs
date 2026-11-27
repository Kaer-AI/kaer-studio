//! HTTP routes: auth, Host/Origin checks, who is calling, tool calls, files
//! with Range, the token, server.json and find_live, the UI fallback.

mod common;

use common::*;
use serde_json::{json, Value};

#[tokio::test]
async fn unauthorized_without_token() {
    let t = start().await;
    let (status, _, body) = json(t.http.get(t.url("/api/state")).send().await.unwrap()).await;
    assert_eq!(status, 401);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["code"], "denied");
    assert!(body["error"]["hint"].as_str().unwrap().contains("Bearer"));

    let resp = t.http.get(t.url("/api/state")).bearer_auth("not-the-token").send().await.unwrap();
    assert_eq!(resp.status(), 401);
    for path in ["/mcp", "/events", "/files?path=x", "/assets/p/h", "/api/thumb?project=p&scene=s"] {
        let resp = t.http.get(t.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 401, "{path} must need a token");
    }
    t.stop().await;
}

#[tokio::test]
async fn state_with_bearer() {
    let t = start().await;
    let (status, headers, body) = json(t.get("/api/state").await).await;
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(body["version"], t.engine.version());
    assert!(body["workspace"].as_str().unwrap().ends_with("workspace"));
    assert!(body["sessions"].is_array());
    t.stop().await;
}

#[tokio::test]
async fn bad_host_and_origin_are_refused() {
    let t = start().await;
    let token = t.server.token();
    let port = t.server.port();
    let resp = t.http.get(t.url("/api/state")).bearer_auth(&token).header("host", format!("evil.example:{port}")).send().await.unwrap();
    assert_eq!(resp.status(), 403);
    let resp = t.http.get(t.url("/")).header("host", format!("evil.example:{port}")).send().await.unwrap();
    assert_eq!(resp.status(), 403, "the UI is protected from DNS rebinding too");

    let resp = t.http.get(t.url("/api/state")).bearer_auth(&token).header("origin", "https://evil.example").send().await.unwrap();
    assert_eq!(resp.status(), 403);
    let resp = t.http.get(t.url("/api/state")).bearer_auth(&token).header("origin", "null").send().await.unwrap();
    assert_eq!(resp.status(), 403);

    // App origins get CORS with credentials (never a wildcard).
    let resp = t.http.get(t.url("/api/state")).bearer_auth(&token).header("origin", "tauri://localhost").send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["access-control-allow-origin"], "tauri://localhost");
    assert_eq!(resp.headers()["access-control-allow-credentials"], "true");

    // Preflight needs no token.
    let resp = t
        .http
        .request(reqwest::Method::OPTIONS, t.url("/api/call/guide"))
        .header("origin", "http://localhost:1420")
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "authorization, content-type, x-evil")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 204);
    assert_eq!(resp.headers()["access-control-allow-origin"], "http://localhost:1420");
    assert_eq!(resp.headers()["access-control-allow-headers"], "authorization, content-type");

    // Vite's dev proxy keeps its own Host.
    let resp = t.http.get(t.url("/api/state")).bearer_auth(&token).header("host", "localhost:1420").send().await.unwrap();
    assert_eq!(resp.status(), 200);
    t.stop().await;
}

#[tokio::test]
async fn auth_sets_cookie_and_redirects() {
    let t = start().await;
    let token = t.server.token();
    let code = t.server.launch_code().unwrap();
    assert_ne!(code, token);
    let resp = t.http.get(t.url(&format!("/auth?code={code}&next=/studio/demo"))).send().await.unwrap();
    assert_eq!(resp.status(), 302);
    assert_eq!(resp.headers()["location"], "/studio/demo");
    let cookie = resp.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.starts_with(&format!("kaer_session_{}=", t.server.port())), "named after the port: {cookie}");
    assert!(!cookie.contains(&token), "the cookie is not the bearer token: {cookie}");
    for attr in ["HttpOnly", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(attr), "{cookie} lacks {attr}");
    }
    let pair = cookie.split(';').next().unwrap().to_string();
    assert_eq!(pair, t.cookie(), "one session secret per server");

    // Launch codes are one-time.
    let resp = t.http.get(t.url(&format!("/auth?code={code}"))).send().await.unwrap();
    assert_eq!(resp.status(), 401, "a used code is refused");
    // ...but a browser that already has the cookie is just redirected.
    let resp = t.http.get(t.url(&format!("/auth?code={code}&next=/x"))).header("cookie", &pair).send().await.unwrap();
    assert_eq!(resp.status(), 302);
    assert_eq!(resp.headers()["location"], "/x");
    // The older parameter name carries a launch code too.
    let code = t.server.launch_code().unwrap();
    let resp = t.http.get(t.url(&format!("/auth?token={code}&next=/"))).send().await.unwrap();
    assert_eq!(resp.status(), 302);

    for next in ["//evil.example/x", "https://evil.example"] {
        let code = t.server.launch_code().unwrap();
        let resp = t.http.get(t.url(&format!("/auth?code={code}&next={next}"))).send().await.unwrap();
        assert_eq!(resp.headers()["location"], "/", "{next}");
    }

    let resp = t.http.get(t.url("/auth?code=wrong")).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    let resp = t.http.get(t.url("/auth?code=wrong")).header("accept", "text/html").send().await.unwrap();
    assert_eq!(resp.status(), 401);
    assert!(resp.headers()["content-type"].to_str().unwrap().starts_with("text/html"));

    // The cookie alone authenticates GETs.
    let resp = t.http.get(t.url("/api/state")).header("cookie", format!("theme=x; {pair}")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    t.stop().await;
}

#[tokio::test]
async fn the_launch_key_trades_for_one_time_codes_and_never_signs_in_from_a_url() {
    let t = start().await;
    let key = t.launch_key().await;
    assert_eq!(key.len(), 64);
    assert_ne!(key, t.server.token(), "the launch key is not the bearer token");

    // Reusable: every trade gives a fresh one-time code and its link.
    let mut codes = Vec::new();
    for _ in 0..2 {
        let (status, _, body) = json(t.trade_key(&key).await).await;
        assert_eq!(status, 200, "{body}");
        let code = body["code"].as_str().unwrap().to_string();
        let url = body["url"].as_str().unwrap();
        assert_eq!(url, format!("{}/auth?code={code}&next=/", t.server.url()));
        assert!(!url.contains(&key), "the key never goes in a URL: {url}");
        let pair = login(&t.http, url).await.expect("the code signs the person in");
        assert_eq!(pair, t.cookie(), "the same person session as any launch code gives");
        assert!(login(&t.http, url).await.is_none(), "the link works once");
        codes.push(code);
    }
    assert_ne!(codes[0], codes[1]);
    // The library client trades it the same way.
    let code = kaer_server::exchange_launch_key(t.server.port(), &key).await.unwrap();
    assert!(login(&t.http, &t.url(&format!("/auth?code={code}"))).await.is_some());
    let live = kaer_server::find_live(t.engine.workspace().root()).await.unwrap();
    let code = kaer_server::sign_in_code(t.engine.config().path(), t.engine.workspace().root(), &live).await.unwrap();
    assert!(login(&t.http, &live.sign_in_url(&code)).await.is_some());

    // A wrong, empty or missing key, or the bearer token, gets no code.
    for bad in ["0".repeat(64), key[..63].to_string(), String::new(), t.server.token()] {
        let (status, _, body) = json(t.trade_key(&bad).await).await;
        assert_eq!(status, 401, "{bad:?}");
        assert!(body.get("code").is_none() && body["error"]["code"] == "denied", "{body}");
    }
    assert_eq!(t.http.post(t.url("/auth/code")).send().await.unwrap().status(), 401);
    let err = kaer_server::exchange_launch_key(t.server.port(), &"0".repeat(64)).await.unwrap_err();
    assert_eq!(err.code.as_str(), "denied", "{err}");
    assert_eq!(t.http.get(t.url("/auth/code")).header(kaer_server::LAUNCH_KEY_HEADER, &key).send().await.unwrap().status(), 405);

    // The key itself never signs in from a URL.
    let resp = t.http.get(t.url(&format!("/auth?key={key}&next=/"))).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    assert!(resp.headers().get("set-cookie").is_none());

    // No web page can trade it: other origins are refused, and the header is
    // not on the CORS allow-list for the app's own origins.
    let resp = t.http.post(t.url("/auth/code")).header(kaer_server::LAUNCH_KEY_HEADER, &key).header("origin", "https://evil.example").send().await.unwrap();
    assert_eq!(resp.status(), 403);
    let resp = t
        .http
        .request(reqwest::Method::OPTIONS, t.url("/auth/code"))
        .header("origin", "http://localhost:1420")
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", kaer_server::LAUNCH_KEY_HEADER)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.headers().get("access-control-allow-headers").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default(), "");
    t.stop().await;
}

#[tokio::test]
async fn servers_of_two_workspaces_keep_their_own_cookies_in_one_browser() {
    let (a, b) = (start().await, start().await);
    assert_ne!(a.cookie_name(), b.cookie_name());
    assert!(a.cookie().starts_with(&format!("{}=", a.cookie_name())), "{}", a.cookie());
    // One browser holds both cookies (cookies are per host, not per port) and
    // sends both to each server: each signs in with its own.
    let jar = format!("{}; {}", a.cookie(), b.cookie());
    for t in [&a, &b] {
        let resp = t.http.get(t.url("/api/state")).header("cookie", &jar).send().await.unwrap();
        assert_eq!(resp.status(), 200, "{} is still signed in", t.server.url());
        // The other server's cookie alone is not this server's session.
    }
    let resp = a.http.get(a.url("/api/state")).header("cookie", b.cookie().replace(&b.cookie_name(), &a.cookie_name())).send().await.unwrap();
    assert_eq!(resp.status(), 401, "another server's session secret is not ours");
    a.stop().await;
    b.stop().await;
}

#[tokio::test]
async fn the_bearer_token_cannot_become_the_person() {
    let t = start().await;
    let token = t.server.token();
    // /auth refuses the bearer token, as a code and as a key.
    for q in [format!("/auth?token={token}"), format!("/auth?code={token}"), format!("/auth?key={token}")] {
        let resp = t.http.get(t.url(&q)).send().await.unwrap();
        assert_eq!(resp.status(), 401, "{q}");
        assert!(resp.headers().get("set-cookie").is_none());
    }
    // The token as a cookie value authenticates nothing.
    let forged = format!("{}={token}", t.cookie_name());
    let resp = t.http.get(t.url("/api/state")).header("cookie", &forged).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    let resp = t
        .http
        .post(t.url("/api/settings"))
        .header("cookie", &forged)
        .header("origin", t.origin())
        .json(&json!({"theme": "dark"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    // With the bearer too it is a script: person-only routes and actions stay closed.
    for path in ["/api/settings", "/api/token/regenerate"] {
        let resp = t
            .http
            .post(t.url(path))
            .bearer_auth(&token)
            .header("cookie", &forged)
            .header("origin", t.origin())
            .json(&json!({"theme": "dark"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{path}");
    }
    let (status, _, body) = json(
        t.http
            .post(t.url("/api/call/project"))
            .bearer_auth(&token)
            .header("cookie", &forged)
            .header("origin", t.origin())
            .json(&json!({"action": "delete", "name": "nothing-here"}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["error"]["code"], "denied", "{body}");
    assert_eq!(t.server.token(), token, "the token was not rotated");
    t.stop().await;
}

#[tokio::test]
async fn cookie_is_the_person_bearer_is_a_script() {
    let t = start().await;
    let delete = json!({"action": "delete", "name": "nothing-here"});

    // Bearer: a script caller; person-only actions are denied by the engine.
    let (status, _, body) = json(t.post("/api/call/project", &delete).await).await;
    assert_eq!(status, 200, "tool errors are 200");
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["code"], "denied", "{body}");

    // Cookie + same-origin Origin: the person; the action reaches the handler.
    let (status, _, body) = json(t.post_person("/api/call/project", &delete).await).await;
    assert_eq!(status, 200);
    assert_ne!(body["error"]["code"], "denied", "{body}");

    // Cookie writes need Origin or Sec-Fetch-Site: same-origin (CSRF).
    let resp = t.http.post(t.url("/api/call/guide")).header("cookie", t.cookie()).json(&json!({})).send().await.unwrap();
    assert_eq!(resp.status(), 403);
    let resp = t
        .http
        .post(t.url("/api/call/guide"))
        .header("cookie", t.cookie())
        .header("sec-fetch-site", "same-origin")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let resp = t
        .http
        .post(t.url("/api/call/guide"))
        .header("cookie", t.cookie())
        .header("sec-fetch-site", "cross-site")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);

    // Person-only routes.
    for (path, body) in [
        ("/api/settings", json!({"theme": "dark"})),
        ("/api/secrets", json!({"name": "x", "value": "y"})),
        ("/api/token/regenerate", json!({})),
        ("/api/focus", json!({"project": null})),
        ("/api/reveal", json!({"path": "/tmp"})),
        ("/api/assistant/send", json!({"text": "hi"})),
    ] {
        let (status, _, b) = json(t.post(path, &body).await).await;
        assert_eq!(status, 403, "{path} must be person-only: {b}");
        assert_eq!(b["error"]["code"], "denied");
    }
    let resp = t.get("/api/connect").await;
    assert_eq!(resp.status(), 403);
    let resp = t.get("/api/secrets").await;
    assert_eq!(resp.status(), 403);
    let resp = t.http.post(t.url("/api/upload?project=p&name=a.png")).bearer_auth(t.server.token()).body(vec![1u8, 2, 3]).send().await.unwrap();
    assert_eq!(resp.status(), 403);

    // ...and the person can use them.
    let (status, _, connect) = json(t.get_person("/api/connect").await).await;
    assert_eq!(status, 200);
    assert_eq!(connect["token"], t.server.token());
    assert_eq!(connect["mcp_url"], format!("{}/mcp", t.server.url()));
    assert_eq!(connect["port"], t.server.port());
    assert_eq!(connect["stdio"], "kaer-studio mcp");
    let (status, _, settings) = json(t.post_person("/api/settings", &json!({"theme": "dark"})).await).await;
    assert_eq!(status, 200, "{settings}");
    assert_eq!(settings["theme"], "dark");
    let (_, _, got) = json(t.get("/api/settings").await).await;
    assert_eq!(got["theme"], "dark");
    let (status, _, _) = json(t.post_person("/api/secrets", &json!({"name": "demo_key", "value": "s3cret"})).await).await;
    assert_eq!(status, 200);
    let (status, _, secrets) = json(t.get_person("/api/secrets").await).await;
    assert_eq!(status, 200);
    assert_eq!(secrets["secrets"]["demo_key"], true);
    assert!(!secrets.to_string().contains("s3cret"), "secret values never leave the engine");
    let (status, _, focus) = json(t.post_person("/api/focus", &json!({"project": null, "frame": 3})).await).await;
    assert_eq!(status, 200, "{focus}");
    assert_eq!(focus["frame"], 3);
    t.stop().await;
}

#[tokio::test]
async fn script_callers_get_one_cli_session_per_name() {
    let t = start().await;
    for _ in 0..2 {
        let resp = t
            .http
            .post(t.url("/api/call/guide"))
            .bearer_auth(t.server.token())
            .header("x-kaer-agent", "render-script")
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
    }
    let (_, _, state) = json(t.get("/api/state").await).await;
    let sessions = state["sessions"].as_array().unwrap();
    let named: Vec<&Value> = sessions.iter().filter(|s| s["name"] == "Render Script").collect();
    assert_eq!(named.len(), 1, "{sessions:?}");
    assert_eq!(named[0]["kind"], "cli");
    assert_eq!(named[0]["calls"], 2);
    t.stop().await;
}

#[tokio::test]
async fn call_guide_and_bad_bodies() {
    let t = start().await;
    let (status, _, body) = json(t.post("/api/call/guide", &json!({})).await).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true, "{body}");
    assert!(!body["text"].as_str().unwrap().is_empty());
    assert!(body["images"].is_array());
    assert!(body["error"].is_null());

    // Empty body = {}.
    let resp = t.http.post(t.url("/api/call/guide")).bearer_auth(t.server.token()).send().await.unwrap();
    let (status, _, body) = json(resp).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);

    let resp = t.http.post(t.url("/api/call/guide")).bearer_auth(t.server.token()).body("{nope").send().await.unwrap();
    let (status, _, body) = json(resp).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "invalid_argument");

    let (status, _, body) = json(t.post("/api/call/eidt", &json!({})).await).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["code"], "not_found");
    assert!(body["error"]["hint"].as_str().unwrap().contains("edit"));

    // Over 32 MB → 413 (raw request: the server answers before reading the body).
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut conn = tokio::net::TcpStream::connect(t.server.addr()).await.unwrap();
        let req = format!(
            "POST /api/call/guide HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            t.server.port(),
            t.server.token(),
            33 * 1024 * 1024
        );
        conn.write_all(req.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 512];
        let n = conn.read(&mut buf).await.unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.starts_with("HTTP/1.1 413"), "{head}");
    }

    // Missing query parameters say where.
    let (status, _, body) = json(t.get("/api/scene?scene=s").await).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["at"], "project");

    // Unknown API path / wrong method: JSON errors.
    let (status, _, body) = json(t.get("/api/nope").await).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    let (status, _, body) = json(t.get("/api/call/guide").await).await;
    assert_eq!(status, 405, "{body}");
    t.stop().await;
}

#[tokio::test]
async fn files_are_limited_to_the_workspace_and_support_ranges() {
    let t = start().await;
    let token = t.server.token();
    let (status, _, body) = json(t.get("/files?path=/etc/passwd").await).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "denied");
    let outside = t.dir.path().join("outside.txt");
    std::fs::write(&outside, b"secret").unwrap();
    let rel = "../outside.txt";
    let (status, _, _) = json(t.get(&format!("/files?path={rel}")).await).await;
    assert_eq!(status, 403, "relative escapes are refused");
    let (status, _, _) = json(t.get(&format!("/files?path={}", outside.display())).await).await;
    assert_eq!(status, 403);

    let exports = t.dir.path().join("workspace").join("demo").join("exports");
    std::fs::create_dir_all(&exports).unwrap();
    let file = exports.join("clip.mp4");
    let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&file, &data).unwrap();
    let path = file.display().to_string();
    let enc = path.replace(' ', "%20");

    let resp = t.get(&format!("/files?path={enc}")).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["accept-ranges"], "bytes");
    assert_eq!(resp.headers()["content-type"], "video/mp4");
    assert!(resp.headers().contains_key("last-modified"));
    let etag = resp.headers()["etag"].to_str().unwrap().to_string();
    assert_eq!(resp.bytes().await.unwrap().as_ref(), data.as_slice());

    let resp = t.http.get(t.url(&format!("/files?path={enc}"))).bearer_auth(&token).header("range", "bytes=0-9").send().await.unwrap();
    assert_eq!(resp.status(), 206);
    assert_eq!(resp.headers()["content-range"], "bytes 0-9/1000");
    assert_eq!(resp.headers()["content-length"], "10");
    assert_eq!(resp.bytes().await.unwrap().as_ref(), &data[0..10]);

    let resp = t.http.get(t.url(&format!("/files?path={enc}"))).bearer_auth(&token).header("range", "bytes=-10").send().await.unwrap();
    assert_eq!(resp.status(), 206);
    assert_eq!(resp.headers()["content-range"], "bytes 990-999/1000");
    assert_eq!(resp.bytes().await.unwrap().as_ref(), &data[990..]);

    let resp = t.http.get(t.url(&format!("/files?path={enc}"))).bearer_auth(&token).header("range", "bytes=5000-").send().await.unwrap();
    assert_eq!(resp.status(), 416);
    assert_eq!(resp.headers()["content-range"], "bytes */1000");

    let resp = t.http.get(t.url(&format!("/files?path={enc}"))).bearer_auth(&token).header("if-none-match", &etag).send().await.unwrap();
    assert_eq!(resp.status(), 304);

    // Media GETs accept ?token= (video elements cannot send headers).
    let resp = t.http.get(t.url(&format!("/files?path={enc}&token={token}"))).header("range", "bytes=100-199").send().await.unwrap();
    assert_eq!(resp.status(), 206);
    assert_eq!(resp.bytes().await.unwrap().len(), 100);
    // ...but not on JSON routes.
    let resp = t.http.get(t.url(&format!("/api/state?token={token}"))).send().await.unwrap();
    assert_eq!(resp.status(), 401);

    let (status, _, _) = json(t.get(&format!("/files?path={}", exports.join("missing.mp4").display().to_string().replace(' ', "%20"))).await).await;
    assert_eq!(status, 404);
    let (status, _, _) = json(t.get(&format!("/files?path={}", exports.display().to_string().replace(' ', "%20"))).await).await;
    assert_eq!(status, 403, "directories are not served");
    t.stop().await;
}

#[tokio::test]
async fn token_regenerate_invalidates_the_old_token() {
    let t = start().await;
    let old = t.server.token();
    let old_key = t.launch_key().await;
    let (status, headers, body) = json(t.post_person("/api/token/regenerate", &json!({})).await).await;
    assert_eq!(status, 200, "{body}");
    let fresh = body["token"].as_str().unwrap().to_string();
    assert_ne!(fresh, old);
    assert_eq!(fresh.len(), 64);
    assert_eq!(t.server.token(), fresh);
    let cookie = headers["set-cookie"].to_str().unwrap();
    assert!(cookie.starts_with(&format!("{}=", t.cookie_name())), "{cookie}");
    assert!(!cookie.contains(&fresh), "the cookie is not the token");
    let fresh_cookie = cookie.split(';').next().unwrap().to_string();
    assert_ne!(fresh_cookie, t.cookie(), "the session secret rotates");

    let resp = t.http.get(t.url("/api/state")).bearer_auth(&old).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    let resp = t.http.get(t.url("/api/state")).header("cookie", t.cookie()).send().await.unwrap();
    assert_eq!(resp.status(), 401, "old cookies stop working too");
    let resp = t.http.get(t.url("/api/state")).header("cookie", &fresh_cookie).send().await.unwrap();
    assert_eq!(resp.status(), 200, "the fresh cookie keeps the UI working");
    let resp = t.http.get(t.url("/api/state")).bearer_auth(&fresh).send().await.unwrap();
    assert_eq!(resp.status(), 200);

    let info = t.engine.workspace().read_server_info().unwrap().unwrap();
    assert_eq!(info.token, fresh, "server.json follows the token");
    assert_eq!(t.engine.token().unwrap(), fresh, "the config dir has the new token");

    // The launch key rotates with the token, and its config-dir file carries the new one.
    let fresh_key = t.launch_key().await;
    assert_ne!(fresh_key, old_key);
    assert_eq!(t.trade_key(&old_key).await.status(), 401, "the old key stops working");
    assert_eq!(t.trade_key(&fresh_key).await.status(), 200);
    t.stop().await;
}

#[tokio::test]
async fn server_file_and_find_live() {
    let t = start().await;
    let root = t.engine.workspace().root().to_path_buf();
    let info = t.engine.workspace().read_server_info().unwrap().expect("server.json written");
    assert_eq!(info.port, t.server.port());
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.token, t.server.token());
    assert_eq!(info.version, t.engine.version());
    assert!(kaer_server::server_file(&root).is_file());

    let live = kaer_server::find_live(&root).await.expect("live server found");
    assert_eq!(live.info, info, "find_live reads what the server wrote");
    assert_eq!(live.url(), t.server.url());
    // server.json is for agents: the person's launch key is not in the workspace...
    let raw: Value = serde_json::from_slice(&std::fs::read(kaer_server::server_file(&root)).unwrap()).unwrap();
    assert!(raw.get("launch_key").is_none(), "{raw}");
    let raw = String::from_utf8(std::fs::read(kaer_server::server_file(&root)).unwrap()).unwrap();
    let key = t.launch_key().await;
    assert!(!raw.contains(&key), "the key is nowhere in server.json");
    // ...but in the per-user config dir, private.
    let config = t.engine.config().path().to_path_buf();
    let key_file = kaer_server::launch_key_file(&config, &root);
    assert!(key_file.starts_with(&config) && key_file.is_file(), "{}", key_file.display());
    assert!(std::fs::read_to_string(&key_file).unwrap().contains(&key));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&kaer_server::server_file(&root)), 0o600, "server.json holds the bearer token");
        assert_eq!(mode(&key_file), 0o600, "the key file holds the launch key");
        assert_eq!(mode(key_file.parent().unwrap()), 0o700);
    }
    // The key only goes with the server its file names.
    let other = kaer_server::LiveServer { info: kaer_store::ServerInfo { started_ms: info.started_ms + 1, ..info.clone() } };
    assert_eq!(kaer_server::read_launch_key(&config, &root, &other), None, "a different server (restarted) gets no key");
    assert_eq!(kaer_server::read_launch_key(&t.dir.path().join("elsewhere"), &root, &live), None);

    let engine = t.engine.clone();
    let dir = t.dir;
    t.server.shutdown().await;
    assert!(engine.workspace().read_server_info().unwrap().is_none(), "server.json removed on shutdown");
    assert!(!key_file.exists(), "the launch-key file removed on shutdown");
    assert!(kaer_server::find_live(&root).await.is_none());

    // A stale file (dead port) is not live.
    let stale = kaer_store::ServerInfo { pid: std::process::id(), port: 1, token: "x".repeat(64), version: "0".into(), started_ms: 0 };
    engine.workspace().write_server_info(&stale).unwrap();
    assert!(kaer_server::find_live(&root).await.is_none());
    engine.shutdown().await;
    drop(dir);
}

#[tokio::test]
async fn engine_shutdown_stops_the_server() {
    let t = start().await;
    t.engine.shutdown().await;
    tokio::time::timeout(std::time::Duration::from_secs(10), t.server.wait()).await.expect("server stops with the engine");
    assert!(!t.server.is_running());
    assert!(t.engine.workspace().read_server_info().unwrap().is_none());
}

#[tokio::test]
async fn ui_fallback_page_and_spa_routes() {
    let t = start().await;
    let resp = t.http.get(t.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 200, "the UI needs no token");
    assert!(resp.headers()["content-type"].to_str().unwrap().starts_with("text/html"));
    let html = resp.text().await.unwrap();
    assert!(html.contains("Kaer Studio"));
    assert!(html.contains("/mcp"));
    assert!(!html.contains(&t.server.token()), "the public page never shows the token");
    let resp = t.http.get(t.url("/studio/demo/shot-01")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let resp = t.http.get(t.url("/kaer.svg")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["content-type"], "image/svg+xml");
    let resp = t.http.get(t.url("/_app/missing.js")).send().await.unwrap();
    assert_eq!(resp.status(), 404);
    t.stop().await;

    // A UI folder: hashed files are immutable, index.html is no-cache, SPA fallback.
    let ui = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ui.path().join("_app")).unwrap();
    std::fs::write(ui.path().join("index.html"), "<!doctype html><title>app</title>").unwrap();
    std::fs::write(ui.path().join("_app").join("index-abc.js"), "console.log(1)").unwrap();
    let t = start_with(Some(ui.path().to_path_buf())).await;
    let resp = t.http.get(t.url("/")).send().await.unwrap();
    assert_eq!(resp.headers()["cache-control"], "no-cache");
    assert!(resp.text().await.unwrap().contains("<title>app</title>"));
    let resp = t.http.get(t.url("/_app/index-abc.js")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["cache-control"], "public, max-age=31536000, immutable");
    assert!(resp.headers()["content-type"].to_str().unwrap().contains("javascript"));
    let resp = t.http.get(t.url("/board/my-project")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert!(resp.text().await.unwrap().contains("<title>app</title>"));
    let resp = t.http.get(t.url("/_app/../index.html")).send().await.unwrap();
    assert_ne!(resp.status(), 500);
    let resp = t.http.post(t.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 405);
    t.stop().await;
}

/// The CSP every HTML page carries on a server at `port`.
fn csp(port: u16) -> String {
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; \
font-src 'self' data:; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port} ipc: http://ipc.localhost; object-src 'none'; \
base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
    )
}

#[tokio::test]
async fn html_pages_carry_a_content_security_policy() {
    let ui = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ui.path().join("_app")).unwrap();
    std::fs::write(ui.path().join("index.html"), "<!doctype html><title>app</title>").unwrap();
    std::fs::write(ui.path().join("_app").join("index-abc.js"), "console.log(1)").unwrap();
    let t = start_with(Some(ui.path().to_path_buf())).await;
    for path in ["/", "/index.html", "/studio/demo/shot-01"] {
        let resp = t.http.get(t.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 200, "{path}");
        let h = resp.headers();
        assert_eq!(h["content-security-policy"], csp(t.server.port()).as_str(), "{path}");
        assert_eq!(h["referrer-policy"], "no-referrer", "{path}");
        assert_eq!(h["x-content-type-options"], "nosniff", "{path}");
    }
    // Scripts keep their own headers (a worker's CSP would come from its response).
    let resp = t.http.get(t.url("/_app/index-abc.js")).send().await.unwrap();
    assert!(resp.headers().get("content-security-policy").is_none());
    assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
    t.stop().await;

    // The built-in page and the expired sign-in page too.
    let t = start().await;
    let resp = t.http.get(t.url("/")).send().await.unwrap();
    assert_eq!(resp.headers()["content-security-policy"], csp(t.server.port()).as_str());
    let resp = t.http.get(t.url("/auth?code=used")).header("accept", "text/html").send().await.unwrap();
    assert_eq!(resp.status(), 401);
    assert_eq!(resp.headers()["content-security-policy"], csp(t.server.port()).as_str());
    t.stop().await;
}

/// A project with a shot "pan" (400×300, 24 frames): a rect at (100, 50) and a
/// camera zooming 1 → 2 over frames 0–10. Returns the project slug.
fn seed_panning_shot(engine: &kaer_engine::Engine) -> String {
    use kaer_core::model::{Ease, Key, Node, Track};
    let (slug, store) = engine.workspace().create_project("Views", kaer_core::ProjectSettings::default()).unwrap();
    let mut s = kaer_core::Scene::new("pan", "pan", kaer_core::SceneKind::Shot, 400, 300, 24);
    s.duration = 24;
    let node: Node = serde_json::from_value(json!({"id": "box", "name": "box", "type": "rect", "x": 100, "y": 50, "w": 40, "h": 30})).unwrap();
    s.roots.push(node.id.clone());
    s.nodes.insert(node.id.clone(), node);
    let key = |frame: u32, v: f64| Key { frame, value: json!(v), ease: Ease::Linear };
    s.tracks.push(Track { target: "camera".into(), prop: "zoom".into(), keys: vec![key(0, 1.0), key(10, 2.0)] });
    store.create_scene(&s).unwrap();
    slug
}

#[tokio::test]
async fn scene_and_frames_take_camera_false_for_the_layout_view() {
    let t = start().await;
    let slug = seed_panning_shot(&t.engine);
    let identity = json!([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let base = format!("/api/scene?project={slug}&scene=pan&frame=5");
    let (status, _, cam) = json(t.get(&base).await).await;
    assert_eq!(status, 200, "{cam}");
    assert_ne!(cam["geom"]["box"]["parent_ctm"], identity, "the default view has the camera in it");
    assert_eq!(cam["camera_at"]["zoom"], json!(1.5));
    let (_, _, same) = json(t.get(&format!("{base}&camera=true")).await).await;
    assert_eq!(same, cam);
    let (status, _, lay) = json(t.get(&format!("{base}&camera=false")).await).await;
    assert_eq!(status, 200, "{lay}");
    assert_eq!(lay["geom"]["box"]["parent_ctm"], identity);
    assert_eq!(lay["geom"]["box"]["bounds"], json!([100.0, 50.0, 40.0, 30.0]));
    assert_eq!(lay["camera_at"], json!({"x": 200.0, "y": 150.0, "zoom": 1.5, "rotate": 0.0}));
    let (status, _, body) = json(t.get(&format!("{base}&camera=nope")).await).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["at"], "camera");
    assert!(body["error"]["hint"].as_str().unwrap().contains("false"), "{body}");

    let frames = format!("/api/frames?project={slug}&scene=pan&from=5&to=5");
    let (_, _, cam_frames) = json(t.get(&frames).await).await;
    let (status, _, lay_frames) = json(t.get(&format!("{frames}&camera=false")).await).await;
    assert_eq!(status, 200);
    assert_eq!(cam_frames["frames"][0], cam["svg"]);
    assert_eq!(lay_frames["frames"][0], lay["svg"]);
    let (status, _, body) = json(t.get(&format!("{frames}&camera=0")).await).await;
    assert_eq!(status, 200, "0 means false: {body}");
    assert_eq!(body, lay_frames);
    t.stop().await;
}

#[tokio::test]
async fn media_routes_report_engine_errors_as_json() {
    let t = start().await;
    let token = t.server.token();
    // Whatever the engine answers (no such project, or not built yet), it is a JSON error, not a crash.
    for path in [
        format!("/api/thumb?project=none&scene=s&token={token}"),
        format!("/assets/none/abcdef?token={token}"),
        format!("/layers/none/s/n/0?token={token}"),
    ] {
        let (status, _, body) = json(t.http.get(t.url(&path)).send().await.unwrap()).await;
        assert!(status >= 400, "{path}: {status}");
        assert_eq!(body["ok"], false, "{path}: {body}");
    }
    let (status, _, body) = json(t.http.get(t.url(&format!("/layers/p/s/n/x?token={token}"))).send().await.unwrap()).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["at"], "cel");
    t.stop().await;
}

#[tokio::test]
async fn an_older_server_gets_a_clear_sign_in_error() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // A server from before `POST /auth/code`: it answers 404.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let old = tokio::spawn(async move {
        let (mut conn, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let _ = conn.read(&mut buf).await;
        conn.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await.unwrap();
    });
    let err = kaer_server::exchange_launch_key(port, &"k".repeat(64)).await.unwrap_err();
    assert_eq!(err.code.as_str(), "unsupported", "{}", err.to_line());
    assert!(err.message.contains("older version") && err.hint.as_deref().is_some_and(|h| h.contains("restart")), "{}", err.to_line());
    old.await.unwrap();
    // No launch-key file for the server (an older one, or one using another
    // config dir): says so, and how to fix it, before any request.
    let dir = tempfile::tempdir().unwrap();
    let info = kaer_store::ServerInfo { pid: 1, port, token: "t".repeat(64), version: "0.0.9".into(), started_ms: 1 };
    let err = kaer_server::sign_in_code(&dir.path().join("cfg"), &dir.path().join("ws"), &kaer_server::LiveServer { info }).await.unwrap_err();
    assert_eq!(err.code.as_str(), "not_found", "{}", err.to_line());
    assert!(err.message.contains("no sign-in key") && err.message.contains("version 0.0.9"), "{}", err.to_line());
    assert!(err.hint.as_deref().is_some_and(|h| h.contains("older version") && h.contains("--config")), "{}", err.to_line());
}
