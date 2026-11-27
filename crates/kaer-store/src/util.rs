//! Small shared helpers: atomic file writes, database error mapping, hex.

use kaer_core::{KaerError, Result};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// How durable an atomic write must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sync {
    /// fsync the file before the rename (config files, single imports).
    Durable,
    /// Skip fsync (bulk tile writes; the OS flushes later).
    Lazy,
}

/// Write `bytes` to `path` atomically: a temp file in the same directory, then
/// rename over the target. With `private` the file is created 0600 on unix.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8], private: bool, sync: Sync) -> Result<()> {
    let dir = path.parent().ok_or_else(|| KaerError::invalid(format!("no parent directory for {}", path.display())))?;
    fs::create_dir_all(dir).map_err(|e| io_err(e, dir))?;
    let tmp = temp_sibling(path);
    let res = write_tmp(&tmp, bytes, private, sync).and_then(|_| fs::rename(&tmp, path).map_err(|e| io_err(e, path)));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn write_tmp(tmp: &Path, bytes: &[u8], private: bool, sync: Sync) -> Result<()> {
    let mut f = open_new(tmp, private).map_err(|e| io_err(e, tmp))?;
    f.write_all(bytes).map_err(|e| io_err(e, tmp))?;
    if sync == Sync::Durable {
        f.sync_all().map_err(|e| io_err(e, tmp))?;
    }
    Ok(())
}

#[cfg(unix)]
fn open_new(path: &Path, private: bool) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    if private {
        o.mode(0o600);
    }
    o.open(path)
}

#[cfg(not(unix))]
fn open_new(path: &Path, _private: bool) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// `<dir>/.<name>.tmp-<random>` next to `path`.
pub(crate) fn temp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tag: String = (0..10).map(|_| fastrand::alphanumeric()).collect();
    path.with_file_name(format!(".{name}.tmp-{tag}"))
}

/// IO error with the path in the message.
pub(crate) fn io_err(e: std::io::Error, path: &Path) -> KaerError {
    KaerError::from(std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

/// The person's home directory from the environment.
pub(crate) fn home_dir() -> Result<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match std::env::var_os(var) {
        Some(v) if !v.is_empty() => Ok(PathBuf::from(v)),
        _ => Err(KaerError::not_found(format!("cannot find the home directory (${var} is not set)"))
            .with_hint("set KAER_STUDIO_HOME / KAER_STUDIO_CONFIG to explicit paths")),
    }
}

/// Map a SQLite error to a `KaerError`.
pub(crate) fn db_err(e: rusqlite::Error) -> KaerError {
    use rusqlite::ErrorCode as C;
    if let rusqlite::Error::SqliteFailure(f, msg) = &e {
        let text = msg.clone().unwrap_or_else(|| f.to_string());
        return match f.code {
            C::DatabaseBusy | C::DatabaseLocked => {
                KaerError::timeout(format!("database busy: {text}")).with_hint("another process holds the project; retry in a moment")
            }
            C::ConstraintViolation if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => {
                KaerError::not_found(format!("referenced row does not exist: {text}"))
            }
            C::ConstraintViolation => KaerError::conflict(format!("database constraint: {text}")),
            C::DatabaseCorrupt | C::NotADatabase => {
                KaerError::io(format!("project database is damaged: {text}")).with_hint("restore the project from .trash or a backup")
            }
            C::ReadOnly | C::PermissionDenied => KaerError::denied(format!("database is read-only: {text}")),
            _ => KaerError::io(format!("database: {text}")),
        };
    }
    KaerError::io(format!("database: {e}"))
}

/// `.db()` on rusqlite results.
pub(crate) trait DbResult<T> {
    fn db(self) -> Result<T>;
}

impl<T> DbResult<T> for rusqlite::Result<T> {
    fn db(self) -> Result<T> {
        self.map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encodes() {
        assert_eq!(hex(&[0, 15, 255, 0xab]), "000fffab");
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        atomic_write(&p, b"one", false, Sync::Durable).unwrap();
        atomic_write(&p, b"two", true, Sync::Lazy).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1);
    }
}
