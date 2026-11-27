//! Small filesystem helpers: atomic writes, safe relative paths, bounded tree walks,
//! file version stamps.

use kaer_core::{KaerError, Result};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Wrap an IO error with what we were doing and where; keeps the error code.
pub(crate) fn io_err(e: std::io::Error, what: &str, path: &Path) -> KaerError {
    let base = KaerError::from(e);
    KaerError { message: format!("{what} {}: {}", path.display(), base.message), ..base }
}

/// A unique-enough suffix for temp names: pid + nanoseconds.
pub(crate) fn temp_suffix() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

/// How long after its mtime a file can be rewritten without the mtime changing: the
/// coarsest common timestamp granularity (FAT: 2 s; HFS+: 1 s) plus slack for clock skew.
pub(crate) const RACY_WINDOW: Duration = Duration::from_secs(3);

/// A file version as `stat` shows it: size and mtime, plus ctime and inode on unix (a
/// rename-over or a `touch` back to an old mtime still changes those).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64, u64),
}

impl Stamp {
    pub(crate) fn of(meta: &fs::Metadata) -> Stamp {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Stamp {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec(), meta.ino()),
        }
    }

    /// True when the file may be rewritten later without changing this stamp, so an equal
    /// stamp does not prove equal content: it was modified less than [`RACY_WINDOW`] before
    /// `seen` (when it was read), or its mtime is unknown or in the future.
    pub(crate) fn is_racy(&self, seen: SystemTime) -> bool {
        match self.modified {
            Some(m) => seen.duration_since(m).map_or(true, |age| age < RACY_WINDOW),
            None => true,
        }
    }
}

/// Write `bytes` to a new file at `path` (replacing any) and flush it to disk.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Flush a folder's entries (creations, renames) to disk. Best effort: folders cannot be
/// opened for this on every platform, and the data itself is already synced.
pub(crate) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Write `bytes` to `path` atomically: temp file in the same folder, fsync, rename, then
/// flush the folder so the rename itself survives a crash.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| io_err(e, "cannot create folder", dir))?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{file_name}.tmp-{}", temp_suffix()));
    let write = || -> std::io::Result<()> {
        write_synced(&tmp, bytes)?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io_err(e, "cannot write", path)
    })?;
    sync_dir(dir);
    Ok(())
}

/// Validate a path relative to a skill folder: no absolute paths, no `..`, no
/// backslashes or NUL. Returns the normalised relative path.
pub(crate) fn clean_rel_path(rel: &str) -> Result<PathBuf> {
    let bad = |why: &str| {
        KaerError::invalid(format!("bad skill file path {rel:?}: {why}"))
            .with_hint("use a path inside the skill folder, e.g. \"references/notes.md\"")
            .at("path")
    };
    if rel.trim().is_empty() {
        return Err(bad("empty"));
    }
    if rel.contains('\0') || rel.contains('\\') {
        return Err(bad("contains a backslash or NUL"));
    }
    if rel.starts_with('/') || Path::new(rel).is_absolute() {
        return Err(bad("absolute paths are not allowed"));
    }
    let mut out = PathBuf::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            Component::ParentDir => return Err(bad("\"..\" is not allowed")),
            Component::RootDir | Component::Prefix(_) => return Err(bad("absolute paths are not allowed")),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(bad("empty"));
    }
    Ok(out)
}

/// Path with `/` separators (stable across platforms).
pub(crate) fn slash_path(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// True for names we never list or copy (`.git`, `.DS_Store`, our temp files).
pub(crate) fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// Read a text file of at most `max` bytes. Rejects binary (non-UTF-8 or NUL) content.
pub(crate) fn read_text_capped(path: &Path, max: u64, shown: &str) -> Result<String> {
    let f = fs::File::open(path).map_err(|e| io_err(e, "cannot open", path))?;
    let mut buf = Vec::new();
    f.take(max + 1).read_to_end(&mut buf).map_err(|e| io_err(e, "cannot read", path))?;
    if buf.len() as u64 > max {
        return Err(KaerError::invalid(format!("{shown} is larger than {} KB", max / 1024))
            .with_hint("skill files are short text; split large references into several files"));
    }
    bytes_to_text(buf, shown)
}

/// UTF-8 text without NUL bytes, else an `unsupported` error.
pub(crate) fn bytes_to_text(buf: Vec<u8>, shown: &str) -> Result<String> {
    if buf.contains(&0) {
        return Err(not_text(shown));
    }
    String::from_utf8(buf).map_err(|_| not_text(shown))
}

fn not_text(shown: &str) -> KaerError {
    KaerError::unsupported(format!("{shown} is not a text file")).with_hint("skill files must be UTF-8 text (markdown, JSON, SVG…)")
}

/// Limits for copying a skill folder.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TreeCaps {
    pub max_file: u64,
    pub max_total: u64,
    pub max_files: usize,
    pub max_depth: usize,
}

/// One file of a planned copy.
#[derive(Clone, Debug)]
pub(crate) struct PlannedFile {
    pub rel: PathBuf,
}

/// Walk `root` (not following symlinks, skipping hidden entries) and list files,
/// failing when a cap is exceeded. Output is sorted by relative path.
pub(crate) fn plan_tree(root: &Path, caps: TreeCaps) -> Result<Vec<PlannedFile>> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut stack: Vec<(PathBuf, usize)> = vec![(PathBuf::new(), 0)];
    while let Some((rel_dir, depth)) = stack.pop() {
        let dir = root.join(&rel_dir);
        let rd = fs::read_dir(&dir).map_err(|e| io_err(e, "cannot read folder", &dir))?;
        for entry in rd {
            let entry = entry.map_err(|e| io_err(e, "cannot read folder", &dir))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden(&name) {
                continue;
            }
            let rel = rel_dir.join(&name);
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| io_err(e, "cannot stat", &entry.path()))?;
            if meta.file_type().is_symlink() {
                tracing::warn!(path = %entry.path().display(), "skipping symlink in skill folder");
                continue;
            }
            if meta.is_dir() {
                if depth + 1 > caps.max_depth {
                    return Err(cap_err(&rel, format!("folders nested deeper than {}", caps.max_depth)));
                }
                stack.push((rel, depth + 1));
            } else if meta.is_file() {
                if meta.len() > caps.max_file {
                    return Err(cap_err(&rel, format!("file larger than {} KB", caps.max_file / 1024)));
                }
                total += meta.len();
                if total > caps.max_total {
                    return Err(cap_err(&rel, format!("skill folder larger than {} MB", caps.max_total / (1024 * 1024))));
                }
                out.push(PlannedFile { rel });
                if out.len() > caps.max_files {
                    return Err(cap_err(&rel_dir, format!("more than {} files", caps.max_files)));
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

fn cap_err(rel: &Path, why: String) -> KaerError {
    KaerError::invalid(format!("skill folder too big: {why}"))
        .with_hint("a skill is a SKILL.md plus a few short reference files; remove large or binary files")
        .at(slash_path(rel))
}

/// List the files of a skill folder for display: relative `/` paths, sorted, hidden
/// entries and symlinks skipped, `SKILL.md` excluded, bounded by `max_files`/`max_depth`.
pub(crate) fn list_files(root: &Path, max_files: usize, max_depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(PathBuf::new(), 0)];
    while let Some((rel_dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(root.join(&rel_dir)) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden(&name) {
                continue;
            }
            let rel = rel_dir.join(&name);
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() && depth < max_depth {
                stack.push((rel, depth + 1));
            } else if ft.is_file() && !(depth == 0 && name == crate::SKILL_FILE) {
                out.push(slash_path(&rel));
                if out.len() >= max_files {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// Create `dest` by building it in a hidden temp folder next to it and renaming.
/// `fill` writes the content into the temp folder; files it writes must be synced
/// ([`write_synced`], [`copy_planned`]). The temp folder's entries are flushed before the
/// rename and the parent after it, so a crash leaves either no `dest` or a complete one.
pub(crate) fn create_dir_atomically(dest: &Path, fill: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let parent = dest.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| io_err(e, "cannot create folder", parent))?;
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = parent.join(format!(".{name}.tmp-{}", temp_suffix()));
    fs::create_dir(&tmp).map_err(|e| io_err(e, "cannot create folder", &tmp))?;
    let result = fill(&tmp).and_then(|_| {
        sync_dirs(&tmp);
        fs::rename(&tmp, dest).map_err(|e| io_err(e, "cannot create", dest))
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    } else {
        sync_dir(parent);
    }
    result
}

/// [`sync_dir`] on `root` and every folder below it (symlinks not followed).
fn sync_dirs(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&dir) {
            stack.extend(rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
        }
        sync_dir(&dir);
    }
}

/// Copy planned files from `src` into `dest` (which exists), flushing each copy to disk
/// ([`sync_copy`]).
pub(crate) fn copy_planned(src: &Path, plan: &[PlannedFile], dest: &Path) -> Result<()> {
    for f in plan {
        let to = dest.join(&f.rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err(e, "cannot create folder", parent))?;
        }
        let from = src.join(&f.rel);
        fs::copy(&from, &to).map_err(|e| io_err(e, "cannot copy", &from))?;
        sync_copy(&to).map_err(|e| io_err(e, "cannot write", &to))?;
    }
    Ok(())
}

/// Flush a file `fs::copy` just wrote. The copy keeps the source's permissions and may be
/// read-only, so it is flushed through a read-only handle, which is enough on unix.
#[cfg(unix)]
fn sync_copy(path: &Path) -> std::io::Result<()> {
    fs::File::open(path)?.sync_all()
}

/// Flush a file `fs::copy` just wrote. Windows flushes only through a handle that may
/// write, so a copy that kept a read-only attribute is left to the OS.
#[cfg(not(unix))]
fn sync_copy(path: &Path) -> std::io::Result<()> {
    match fs::OpenOptions::new().write(true).open(path) {
        Ok(f) => f.sync_all(),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths() {
        assert_eq!(clean_rel_path("references/a.md").unwrap(), PathBuf::from("references/a.md"));
        assert_eq!(clean_rel_path("./a.md").unwrap(), PathBuf::from("a.md"));
        for bad in ["", "  ", "../x", "a/../../x", "/etc/passwd", "a\\..\\b", "a\0b", ".", "./"] {
            assert!(clean_rel_path(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn atomic_write_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/state.json");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
        let names: Vec<_> = fs::read_dir(dir.path().join("sub")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names.len(), 1, "no temp files left behind");
    }

    #[test]
    fn text_checks() {
        assert!(bytes_to_text(vec![0x66, 0x00], "x").is_err());
        assert!(bytes_to_text(vec![0xff, 0xfe], "x").is_err());
        assert_eq!(bytes_to_text(b"ok".to_vec(), "x").unwrap(), "ok");
    }

    #[test]
    fn plan_caps() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "a").unwrap();
        fs::create_dir(dir.path().join("refs")).unwrap();
        fs::write(dir.path().join("refs/b.md"), "bb").unwrap();
        fs::write(dir.path().join(".hidden"), "x").unwrap();
        let caps = TreeCaps { max_file: 10, max_total: 100, max_files: 10, max_depth: 2 };
        let plan = plan_tree(dir.path(), caps).unwrap();
        let rels: Vec<String> = plan.iter().map(|p| slash_path(&p.rel)).collect();
        assert_eq!(rels, vec!["a.md", "refs/b.md"]);
        let tight = TreeCaps { max_file: 1, ..caps };
        assert!(plan_tree(dir.path(), tight).is_err());
        let few = TreeCaps { max_files: 1, ..caps };
        assert!(plan_tree(dir.path(), few).is_err());
        let shallow = TreeCaps { max_depth: 0, ..caps };
        assert!(plan_tree(dir.path(), shallow).is_err());
    }
}
