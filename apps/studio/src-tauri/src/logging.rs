//! Logging: tracing to stderr and to a size-rotated file in the OS log dir
//! (macOS `~/Library/Logs/Kaer Studio/kaer-studio.log`).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

/// Log file name inside [`log_dir`].
pub const LOG_FILE: &str = "kaer-studio.log";
/// Rotate when the current file would grow past this size.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Rotated files kept next to the current one (`kaer-studio.log.1` … `.N`).
pub const KEEP: usize = 3;
/// Default filter when `RUST_LOG` is not set.
const DEFAULT_FILTER: &str = "info,tao=warn,wry=warn";

/// The OS log directory for the app: macOS `~/Library/Logs/Kaer Studio`,
/// Windows `%LOCALAPPDATA%\Kaer Studio\logs`, elsewhere
/// `$XDG_STATE_HOME/kaer-studio/logs` (default `~/.local/state/kaer-studio/logs`).
pub fn log_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|h| h.join("Library").join("Logs").join("Kaer Studio"));
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Kaer Studio").join("logs"));
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| h.join(".local").join("state")))?;
    Some(state.join("kaer-studio").join("logs"))
}

/// Install the global subscriber. Returns the log file path when the file
/// sink could be opened (stderr logging works either way).
pub fn init() -> Option<PathBuf> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let file = log_dir().and_then(|dir| RotatingFile::open(&dir.join(LOG_FILE), MAX_BYTES, KEEP).ok());
    let path = file.as_ref().map(|f| f.path().to_path_buf());
    let stderr = fmt::layer().with_writer(io::stderr).with_target(true);
    let file_layer = file.map(|f| fmt::layer().with_ansi(false).with_target(true).with_writer(f));
    let _ = tracing_subscriber::registry().with(filter).with(stderr).with(file_layer).try_init();
    path
}

/// An append-only log file that rotates by size: when a write would push it
/// past `max_bytes`, `log` becomes `log.1`, `log.1` becomes `log.2`, … and the
/// oldest beyond `keep` is dropped. Cloning shares the same file.
#[derive(Clone)]
pub struct RotatingFile {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    max_bytes: u64,
    keep: usize,
    state: Mutex<State>,
}

struct State {
    file: File,
    len: u64,
}

impl RotatingFile {
    /// Open (creating the directory and file) `path` for appending.
    pub fn open(path: &Path, max_bytes: u64, keep: usize) -> io::Result<RotatingFile> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = append(path)?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let inner = Inner { path: path.to_path_buf(), max_bytes: max_bytes.max(1), keep, state: Mutex::new(State { file, len }) };
        Ok(RotatingFile { inner: Arc::new(inner) })
    }

    /// The current log file.
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// `path.N` for rotation slot `n` (1 = newest rotated file).
    fn slot(&self, n: usize) -> PathBuf {
        let mut name = self.inner.path.as_os_str().to_os_string();
        name.push(format!(".{n}"));
        PathBuf::from(name)
    }

    /// Shift rotated files up one slot and start a fresh current file.
    fn rotate(&self, state: &mut State) -> io::Result<()> {
        let keep = self.inner.keep;
        if keep == 0 {
            state.file = File::create(&self.inner.path)?;
            state.len = 0;
            return Ok(());
        }
        let _ = fs::remove_file(self.slot(keep));
        for n in (1..keep).rev() {
            let from = self.slot(n);
            if from.exists() {
                fs::rename(&from, self.slot(n + 1))?;
            }
        }
        state.file.flush()?;
        fs::rename(&self.inner.path, self.slot(1))?;
        state.file = append(&self.inner.path)?;
        state.len = 0;
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.inner.state.lock().map_err(|_| io::Error::other("log file lock poisoned"))?;
        if state.len > 0 && state.len + buf.len() as u64 > self.inner.max_bytes {
            // A failed rotation must not lose the line: keep writing to the current file.
            let _ = self.rotate(&mut state);
        }
        let n = state.file.write(buf)?;
        state.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.inner.state.lock().map_err(|_| io::Error::other("log file lock poisoned"))?;
        state.file.flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingFile {
    type Writer = RotatingFile;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kaer-studio-app-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn rotates_by_size_and_keeps_n() {
        let dir = temp_dir("rotate");
        let path = dir.join("app.log");
        let mut log = RotatingFile::open(&path, 10, 2).expect("open");
        for line in ["aaaaaaaa\n", "bbbbbbbb\n", "cccccccc\n", "dddddddd\n"] {
            log.write_all(line.as_bytes()).expect("write");
        }
        log.flush().expect("flush");
        let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
        assert_eq!(read(path.clone()), "dddddddd\n");
        assert_eq!(read(dir.join("app.log.1")), "cccccccc\n");
        assert_eq!(read(dir.join("app.log.2")), "bbbbbbbb\n");
        assert!(!dir.join("app.log.3").exists(), "only `keep` rotated files remain");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn appends_to_existing_file_and_counts_its_size() {
        let dir = temp_dir("append");
        let path = dir.join("app.log");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(&path, "12345678\n").expect("seed");
        let mut log = RotatingFile::open(&path, 12, 1).expect("open");
        log.write_all(b"xy\n").expect("write");
        assert_eq!(fs::read_to_string(&path).unwrap_or_default(), "12345678\nxy\n");
        log.write_all(b"z\n").expect("write");
        assert_eq!(fs::read_to_string(&path).unwrap_or_default(), "z\n");
        assert_eq!(fs::read_to_string(dir.join("app.log.1")).unwrap_or_default(), "12345678\nxy\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_line_goes_to_an_empty_file_without_looping() {
        let dir = temp_dir("big");
        let path = dir.join("app.log");
        let mut log = RotatingFile::open(&path, 4, 1).expect("open");
        log.write_all(b"0123456789\n").expect("write");
        assert_eq!(fs::read_to_string(&path).unwrap_or_default(), "0123456789\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_dir_is_named_for_the_app() {
        if let Some(dir) = log_dir() {
            let s = dir.to_string_lossy().to_lowercase();
            assert!(s.contains("kaer studio") || s.contains("kaer-studio"), "{s}");
        }
    }
}
