//! Finding and identifying the ffmpeg executable.

use kaer_core::{KaerError, Result};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::SystemTime;

/// Environment variable naming an ffmpeg executable.
pub const ENV_VAR: &str = "KAER_FFMPEG";

/// Hint shown when ffmpeg is needed but missing.
pub const INSTALL_HINT: &str =
    "install ffmpeg (macOS: brew install ffmpeg; Linux: your package manager; Windows: put ffmpeg.exe in C:\\ffmpeg\\bin) or set KAER_FFMPEG to its path; GIF and APNG exports work without it";

/// The capability line when mp4/webm cannot be written. Project info shows
/// [`VideoStatus::line`]; export errors and fallbacks repeat this.
pub const MISSING_LINE: &str = "export: mp4/webm need ffmpeg — install it or set Settings → Rendering";

const FALLBACK_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "C:\\ffmpeg\\bin"];

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

fn is_executable_file(p: &Path) -> bool {
    match std::fs::metadata(p) {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        _ => false,
    }
}

/// Resolve a user-supplied path: a file, or a folder that contains ffmpeg.
fn resolve(p: &Path) -> Option<PathBuf> {
    if is_executable_file(p) {
        return Some(p.to_path_buf());
    }
    let inside = p.join(exe_name());
    if is_executable_file(&inside) {
        return Some(inside);
    }
    None
}

/// Find ffmpeg: `override_path` (file or folder), then `$KAER_FFMPEG`, then
/// every `PATH` entry, then `/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`,
/// `C:\ffmpeg\bin`. Returns the first executable found.
pub fn locate(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if let Some(found) = resolve(p) {
            return Some(found);
        }
    }
    if let Some(v) = std::env::var_os(ENV_VAR) {
        if !v.is_empty() {
            if let Some(found) = resolve(Path::new(&v)) {
                return Some(found);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let cand = dir.join(exe_name());
            if is_executable_file(&cand) {
                return Some(cand);
            }
        }
    }
    FALLBACK_DIRS.iter().map(|d| Path::new(d).join(exe_name())).find(|p| is_executable_file(p))
}

/// [`locate`] or an `unsupported` error with an install hint.
pub fn require(override_path: Option<&Path>) -> Result<PathBuf> {
    locate(override_path).ok_or_else(|| KaerError::unsupported("ffmpeg was not found").with_hint(INSTALL_HINT))
}

/// Version string of the ffmpeg at `path` (e.g. `"6.1.1"` or `"N-112345-g…"`),
/// from the first line of `ffmpeg -version`.
pub fn version(path: &Path) -> Result<String> {
    let out = Command::new(path)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| KaerError::unsupported(format!("cannot run {}: {e}", path.display())).with_hint(INSTALL_HINT))?;
    if !out.status.success() {
        return Err(KaerError::unsupported(format!("{} -version failed ({})", path.display(), out.status)).with_hint(INSTALL_HINT));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_version(&text).ok_or_else(|| KaerError::unsupported(format!("{} does not look like ffmpeg", path.display())).with_hint(INSTALL_HINT))
}

/// Extract the version token from `ffmpeg -version` output.
pub fn parse_version(text: &str) -> Option<String> {
    let first = text.lines().next()?.trim();
    let rest = first.strip_prefix("ffmpeg version ")?;
    rest.split_whitespace().next().map(str::to_string)
}

/// Whether mp4/webm export works on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoStatus {
    /// The ffmpeg found (see [`locate`]).
    pub path: Option<PathBuf>,
    /// Its version, when it runs and identifies as ffmpeg.
    pub version: Option<String>,
}

impl VideoStatus {
    /// True when ffmpeg was found and runs.
    pub fn ready(&self) -> bool {
        self.version.is_some()
    }

    /// `export: mp4/webm ready (ffmpeg 7.1)`, else [`MISSING_LINE`].
    pub fn line(&self) -> String {
        match &self.version {
            Some(v) => format!("export: mp4/webm ready (ffmpeg {v})"),
            None => MISSING_LINE.to_string(),
        }
    }
}

/// [`locate`] ffmpeg (`override_path` first) and check that it runs. The
/// version is cached per executable until the file changes, so this is cheap
/// to call on every `project info`.
pub fn video_status(override_path: Option<&Path>) -> VideoStatus {
    let path = locate(override_path);
    let version = path.as_deref().and_then(version_cached);
    VideoStatus { path, version }
}

/// [`version`] remembered per (path, modified time, length); `None` when the
/// file does not run as ffmpeg.
fn version_cached(path: &Path) -> Option<String> {
    type Seen = HashMap<PathBuf, ((Option<SystemTime>, u64), Option<String>)>;
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok(), meta.len());
    if let Some((at, v)) = seen.lock().get(path) {
        if *at == stamp {
            return v.clone();
        }
    }
    let v = version(path).ok();
    seen.lock().insert(path.to_path_buf(), (stamp, v.clone()));
    v
}
