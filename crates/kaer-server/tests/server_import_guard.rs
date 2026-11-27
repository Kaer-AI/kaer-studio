//! Imports from disk never read Kaer's private folders. An agent holding the
//! bearer token calls the two tools that take a file path, `library import`
//! and `film audio_add`, at the workspace's `.kaer` folder (`server.json`: the
//! bearer token) and the config dir (token, the person's launch key), spelled
//! directly, through `..`, and through symlinks: each is `denied at path`, no
//! asset is recorded and nothing secret is echoed. Ordinary imports still work.

mod common;

use base64::Engine as _;
use common::{json, start, TestServer};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// A mono 16-bit PCM WAV of `ms` milliseconds of silence.
fn wav(ms: u32) -> Vec<u8> {
    let rate = 8000u32;
    let data_len = rate * ms / 1000 * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}

/// Call `tool` with `args` as an agent (bearer token): the result body.
async fn call(t: &TestServer, tool: &str, args: Value) -> Value {
    let (status, _, body) = json(t.post(&format!("/api/call/{tool}"), &args).await).await;
    assert_eq!(status, 200, "{body}");
    body
}

fn path_str(p: &Path) -> String {
    p.display().to_string()
}

/// The secrets an import must never read back, and where they live.
struct Private {
    server_json: PathBuf,
    token_file: PathBuf,
    launch_file: PathBuf,
    secrets: Vec<String>,
}

async fn private(t: &TestServer) -> Private {
    let root = t.engine.workspace().root().to_path_buf();
    let config = t.engine.config().path().to_path_buf();
    let server_json = root.join(".kaer").join("server.json");
    let token_file = config.join("token");
    let launch_file = kaer_server::launch_key_file(&config, &root);
    for f in [&server_json, &token_file, &launch_file] {
        assert!(f.is_file(), "{} exists", f.display());
    }
    Private { server_json, token_file, launch_file, secrets: vec![t.server.token(), t.launch_key().await] }
}

fn assert_denied(body: &Value, p: &Private, what: &str) {
    assert_eq!(body["ok"], false, "{what}: {body}");
    assert_eq!(body["error"]["code"], "denied", "{what}: {body}");
    assert_eq!(body["error"]["at"], "path", "{what}: {body}");
    assert!(body["error"]["hint"].as_str().is_some_and(|h| !h.is_empty()), "{what}: says how to fix it: {body}");
    let text = body.to_string();
    for s in &p.secrets {
        assert!(!text.contains(s.as_str()), "{what}: nothing secret is echoed: {body}");
    }
}

#[tokio::test]
async fn imports_refuse_kaers_private_folders_however_the_path_is_spelled() {
    let t = start().await;
    let p = private(&t).await;
    let created = call(&t, "project", json!({"action": "create", "name": "Guard"})).await;
    assert_eq!(created["ok"], true, "{created}");
    let project = created["data"]["id"].as_str().unwrap().to_string();
    let root = t.engine.workspace().root().to_path_buf();

    let mut paths = vec![
        ("server.json", p.server_json.clone()),
        ("the config token", p.token_file.clone()),
        ("the launch-key file", p.launch_file.clone()),
        ("a .. spelling", root.join(&project).join("..").join(".kaer").join("server.json")),
    ];
    #[cfg(unix)]
    {
        let links = t.dir.path().join("links");
        std::fs::create_dir_all(&links).unwrap();
        // A media-looking name pointing at the token, and a folder link into .kaer.
        std::os::unix::fs::symlink(&p.token_file, links.join("hana.png")).unwrap();
        std::os::unix::fs::symlink(&p.launch_file, links.join("theme.wav")).unwrap();
        std::os::unix::fs::symlink(root.join(".kaer"), links.join("refs")).unwrap();
        paths.push(("a symlinked file", links.join("hana.png")));
        paths.push(("a symlinked audio file", links.join("theme.wav")));
        paths.push(("a symlinked folder", links.join("refs").join("server.json")));
    }

    for (what, path) in &paths {
        let body = call(&t, "library", json!({"action": "import", "project": project, "path": path_str(path)})).await;
        assert_denied(&body, &p, &format!("library import of {what}"));
        let body = call(&t, "film", json!({"action": "audio_add", "project": project, "path": path_str(path)})).await;
        assert_denied(&body, &p, &format!("film audio_add of {what}"));
    }
    let listed = call(&t, "library", json!({"action": "list", "project": project, "kind": "assets"})).await;
    assert_eq!(listed["data"]["assets"], json!([]), "nothing was recorded: {listed}");

    // Ordinary files (also through a symlink) still import.
    let refs = t.dir.path().join("refs");
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::write(refs.join("dot.png"), base64::engine::general_purpose::STANDARD.decode(PNG_1X1).unwrap()).unwrap();
    std::fs::write(refs.join("theme.wav"), wav(500)).unwrap();
    let body = call(&t, "library", json!({"action": "import", "project": project, "path": path_str(&refs.join("dot.png"))})).await;
    assert_eq!(body["ok"], true, "{body}");
    assert!(body["text"].as_str().unwrap().starts_with("imported "), "{body}");
    let body = call(&t, "film", json!({"action": "audio_add", "project": project, "path": path_str(&refs.join("theme.wav")), "start": 0})).await;
    assert_eq!(body["ok"], true, "{body}");
    #[cfg(unix)]
    {
        let link = t.dir.path().join("links").join("dot-link.png");
        std::os::unix::fs::symlink(refs.join("dot.png"), &link).unwrap();
        let body = call(&t, "library", json!({"action": "import", "project": project, "path": path_str(&link)})).await;
        assert_eq!(body["ok"], true, "a symlink to an ordinary file imports: {body}");
    }
    let listed = call(&t, "library", json!({"action": "list", "project": project, "kind": "assets"})).await;
    let kinds: Vec<&str> = listed["data"]["assets"].as_array().unwrap().iter().filter_map(|a| a["kind"].as_str()).collect();
    assert_eq!(kinds.len(), 2, "the image (imported twice, stored once) and the audio: {listed}");
    t.stop().await;
}
