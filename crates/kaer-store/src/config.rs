//! The per-user config dir: settings, server token, external connections,
//! skills state and provider secrets. Every write is atomic (temp + rename);
//! `token` and `secrets.json` are 0600 on unix.

use crate::util::{atomic_write, hex, home_dir, io_err, Sync};
use kaer_core::{now_ms, KaerError, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Environment variable overriding the config dir.
pub const CONFIG_ENV: &str = "KAER_STUDIO_CONFIG";
/// Application id used as the config folder name.
pub const APP_ID: &str = "ai.kaer.studio";
/// Settings file name.
pub const SETTINGS_FILE: &str = "settings.json";
/// Server token file name.
pub const TOKEN_FILE: &str = "token";
/// External MCP connections file name.
pub const CONNECTIONS_FILE: &str = "connections.json";
/// Skills enable/disable state file name.
pub const SKILLS_STATE_FILE: &str = "skills-state.json";
/// Provider secrets file name.
pub const SECRETS_FILE: &str = "secrets.json";
/// User skills folder name.
pub const SKILLS_DIR: &str = "skills";
/// Most recent projects remembered in settings.
pub const MAX_RECENT: usize = 12;

/// UI theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the OS.
    #[default]
    System,
    /// Light.
    Light,
    /// Dark.
    Dark,
}

/// Built-in assistant provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Anthropic Messages API.
    #[default]
    Anthropic,
    /// OpenAI-compatible chat completions.
    Openai,
    /// Offline scripted provider (tests, demo).
    Mock,
}

/// Local server settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    /// Port on 127.0.0.1 (default 4777).
    pub port: u16,
}

impl Default for ServerSettings {
    fn default() -> Self {
        ServerSettings { port: 4777 }
    }
}

/// Built-in assistant settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    /// Which provider.
    pub provider: Provider,
    /// Model name (default `claude-opus-5-5`).
    pub model: String,
    /// Custom API base URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Reasoning effort hint (default `high`).
    pub effort: String,
    /// Fall back to other models on overload.
    pub fallbacks: bool,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        AssistantSettings { provider: Provider::Anthropic, model: "claude-opus-5-5".into(), base_url: None, effort: "high".into(), fallbacks: true }
    }
}

/// Rendering/export settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderingSettings {
    /// Explicit ffmpeg binary; `None` = search PATH.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<PathBuf>,
    /// Default render size, longest edge px (768).
    pub default_size: u32,
}

impl Default for RenderingSettings {
    fn default() -> Self {
        RenderingSettings { ffmpeg_path: None, default_size: 768 }
    }
}

/// `settings.json`. Unknown keys are kept on save.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// UI theme.
    pub theme: Theme,
    /// Workspace root override (else `KAER_STUDIO_HOME` / `~/Kaer Studio`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PathBuf>,
    /// Local server.
    pub server: ServerSettings,
    /// Built-in assistant.
    pub assistant: AssistantSettings,
    /// Rendering.
    pub rendering: RenderingSettings,
    /// Recently opened project slugs, most recent first.
    pub recent_projects: Vec<String>,
    /// Keys this build does not know (kept for forward compatibility).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Settings {
    /// Move `slug` to the front of the recent list (deduped, capped).
    pub fn push_recent(&mut self, slug: &str) {
        self.recent_projects.retain(|s| s != slug);
        self.recent_projects.insert(0, slug.to_string());
        self.recent_projects.truncate(MAX_RECENT);
    }
}

/// The config directory.
#[derive(Clone, Debug)]
pub struct ConfigDir {
    dir: PathBuf,
}

impl ConfigDir {
    /// `$KAER_STUDIO_CONFIG`, else the OS app-config dir + `ai.kaer.studio`:
    /// macOS `~/Library/Application Support`, Windows `%APPDATA%`,
    /// others `$XDG_CONFIG_HOME` or `~/.config`.
    pub fn default_path() -> Result<PathBuf> {
        if let Some(v) = env_path(CONFIG_ENV) {
            return Ok(v);
        }
        let base = if cfg!(target_os = "macos") {
            home_dir()?.join("Library").join("Application Support")
        } else if cfg!(windows) {
            match env_path("APPDATA") {
                Some(p) => p,
                None => home_dir()?.join("AppData").join("Roaming"),
            }
        } else {
            match env_path("XDG_CONFIG_HOME").filter(|p| p.is_absolute()) {
                Some(p) => p,
                None => home_dir()?.join(".config"),
            }
        };
        Ok(base.join(APP_ID))
    }

    /// Open (creating) the config dir at `dir`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<ConfigDir> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|e| io_err(e, &dir))?;
        Ok(ConfigDir { dir })
    }

    /// Open the default config dir.
    pub fn open_default() -> Result<ConfigDir> {
        Self::open(Self::default_path()?)
    }

    /// The folder.
    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// `<config>/skills` (user skills; created on demand).
    pub fn skills_dir(&self) -> PathBuf {
        self.dir.join(SKILLS_DIR)
    }

    // ───────────────────────────── settings ─────────────────────────────

    /// Read settings; defaults when missing. A corrupt file is moved aside to
    /// `settings.json.bad-<ts>` and defaults are returned.
    pub fn load_settings(&self) -> Result<Settings> {
        let path = self.dir.join(SETTINGS_FILE);
        let Some(bytes) = read_opt(&path)? else {
            return Ok(Settings::default());
        };
        match serde_json::from_slice(&bytes) {
            Ok(s) => Ok(s),
            Err(e) => {
                let aside = self.dir.join(format!("{SETTINGS_FILE}.bad-{}", now_ms()));
                tracing::warn!(error = %e, aside = %aside.display(), "settings.json is unreadable; using defaults");
                fs::rename(&path, &aside).map_err(|e| io_err(e, &path))?;
                Ok(Settings::default())
            }
        }
    }

    /// Write settings atomically.
    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.write_json(SETTINGS_FILE, settings, false)
    }

    // ───────────────────────────── token ─────────────────────────────

    /// The server bearer token, created (32 random bytes, hex) on first use.
    pub fn token(&self) -> Result<String> {
        let path = self.dir.join(TOKEN_FILE);
        if let Some(bytes) = read_opt(&path)? {
            let t = String::from_utf8_lossy(&bytes).trim().to_string();
            if t.len() >= 32 && t.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(t);
            }
            tracing::warn!("token file is malformed; regenerating");
        }
        self.regenerate_token()
    }

    /// Replace the token with a fresh one and return it.
    pub fn regenerate_token(&self) -> Result<String> {
        let token = random_token()?;
        atomic_write(&self.dir.join(TOKEN_FILE), token.as_bytes(), true, Sync::Durable)?;
        Ok(token)
    }

    // ───────────────────────────── opaque docs ─────────────────────────────

    /// `connections.json` (owned by the MCP hub); `None` when missing.
    pub fn connections(&self) -> Result<Option<Value>> {
        self.read_json(CONNECTIONS_FILE)
    }

    /// Write `connections.json`.
    pub fn save_connections(&self, value: &Value) -> Result<()> {
        self.write_json(CONNECTIONS_FILE, value, false)
    }

    /// `skills-state.json` (owned by the skills registry); `None` when missing.
    pub fn skills_state(&self) -> Result<Option<Value>> {
        self.read_json(SKILLS_STATE_FILE)
    }

    /// Write `skills-state.json`.
    pub fn save_skills_state(&self, value: &Value) -> Result<()> {
        self.write_json(SKILLS_STATE_FILE, value, false)
    }

    // ───────────────────────────── secrets ─────────────────────────────

    /// Provider secrets by name; empty when missing.
    pub fn secrets(&self) -> Result<BTreeMap<String, String>> {
        Ok(self.read_json(SECRETS_FILE)?.unwrap_or_default())
    }

    /// One secret.
    pub fn secret(&self, key: &str) -> Result<Option<String>> {
        Ok(self.secrets()?.remove(key))
    }

    /// Replace all secrets (0600).
    pub fn save_secrets(&self, secrets: &BTreeMap<String, String>) -> Result<()> {
        self.write_json(SECRETS_FILE, secrets, true)
    }

    /// Set (`Some`) or remove (`None`) one secret.
    pub fn set_secret(&self, key: &str, value: Option<&str>) -> Result<()> {
        let mut all = self.secrets()?;
        match value {
            Some(v) => {
                all.insert(key.to_string(), v.to_string());
            }
            None => {
                all.remove(key);
            }
        }
        self.save_secrets(&all)
    }

    fn read_json<T: DeserializeOwned>(&self, file: &str) -> Result<Option<T>> {
        let path = self.dir.join(file);
        match read_opt(&path)? {
            None => Ok(None),
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| KaerError::invalid(format!("{} is not valid JSON: {e}", path.display())).with_hint("fix or remove the file")),
        }
    }

    fn write_json<T: Serialize + ?Sized>(&self, file: &str, value: &T, private: bool) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(value)?;
        bytes.push(b'\n');
        atomic_write(&self.dir.join(file), &bytes, private, Sync::Durable)
    }
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn read_opt(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(e, path)),
    }
}

/// 32 bytes from the OS CSPRNG as 64 lowercase hex chars.
pub fn random_token() -> Result<String> {
    let mut buf = [0u8; 32];
    getrandom::getrandom(&mut buf).map_err(|e| KaerError::internal(format!("no OS randomness: {e}")))?;
    Ok(hex(&buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> (tempfile::TempDir, ConfigDir) {
        let d = tempfile::tempdir().unwrap();
        let c = ConfigDir::open(d.path().join("cfg")).unwrap();
        (d, c)
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn settings_defaults_and_roundtrip() {
        let (_d, c) = cfg();
        let s = c.load_settings().unwrap();
        assert_eq!(s.server.port, 4777);
        assert_eq!(s.assistant.model, "claude-opus-5-5");
        assert_eq!(s.assistant.effort, "high");
        assert!(s.assistant.fallbacks);
        assert_eq!(s.rendering.default_size, 768);
        assert_eq!(s.theme, Theme::System);

        let mut s = s;
        s.theme = Theme::Dark;
        s.push_recent("a");
        s.push_recent("b");
        s.push_recent("a");
        s.extra.insert("future".into(), Value::from(1));
        c.save_settings(&s).unwrap();
        let back = c.load_settings().unwrap();
        assert_eq!(back, s);
        assert_eq!(back.recent_projects, vec!["a", "b"]);
    }

    #[test]
    fn partial_and_corrupt_settings() {
        let (_d, c) = cfg();
        fs::write(c.path().join(SETTINGS_FILE), br#"{"assistant":{"provider":"mock"}}"#).unwrap();
        let s = c.load_settings().unwrap();
        assert_eq!(s.assistant.provider, Provider::Mock);
        assert_eq!(s.assistant.model, "claude-opus-5-5");
        fs::write(c.path().join(SETTINGS_FILE), b"{oops").unwrap();
        assert_eq!(c.load_settings().unwrap(), Settings::default());
        assert!(!c.path().join(SETTINGS_FILE).exists());
        let aside = fs::read_dir(c.path()).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().starts_with("settings.json.bad-"));
        assert!(aside);
    }

    #[test]
    fn token_is_stable_private_and_regenerates() {
        let (_d, c) = cfg();
        let t = c.token().unwrap();
        assert_eq!(t.len(), 64);
        assert!(t.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(c.token().unwrap(), t);
        #[cfg(unix)]
        assert_eq!(mode(&c.path().join(TOKEN_FILE)), 0o600);
        let t2 = c.regenerate_token().unwrap();
        assert_ne!(t, t2);
        assert_eq!(c.token().unwrap(), t2);
        fs::write(c.path().join(TOKEN_FILE), "short").unwrap();
        assert_eq!(c.token().unwrap().len(), 64);
    }

    #[test]
    fn secrets_are_private() {
        let (_d, c) = cfg();
        assert!(c.secrets().unwrap().is_empty());
        c.set_secret("anthropic", Some("k1")).unwrap();
        c.set_secret("openai", Some("k2")).unwrap();
        c.set_secret("openai", None).unwrap();
        assert_eq!(c.secret("anthropic").unwrap().as_deref(), Some("k1"));
        assert_eq!(c.secret("openai").unwrap(), None);
        #[cfg(unix)]
        assert_eq!(mode(&c.path().join(SECRETS_FILE)), 0o600);
        // Atomic writes leave no temp files behind.
        let stray = fs::read_dir(c.path()).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().contains(".tmp-"));
        assert!(!stray);
    }

    #[test]
    fn opaque_documents() {
        let (_d, c) = cfg();
        assert_eq!(c.connections().unwrap(), None);
        let v = serde_json::json!({"servers": [{"id": "x"}]});
        c.save_connections(&v).unwrap();
        assert_eq!(c.connections().unwrap(), Some(v.clone()));
        c.save_skills_state(&v).unwrap();
        assert_eq!(c.skills_state().unwrap(), Some(v));
        fs::write(c.path().join(CONNECTIONS_FILE), "nope").unwrap();
        assert_eq!(c.connections().unwrap_err().code, kaer_core::ErrorCode::InvalidArgument);
    }

    #[test]
    fn default_path_ends_with_app_id() {
        if std::env::var_os(CONFIG_ENV).is_none() {
            if let Ok(p) = ConfigDir::default_path() {
                assert!(p.ends_with(APP_ID));
            }
        }
    }
}
