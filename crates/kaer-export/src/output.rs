//! Export results, output naming and atomic file writes.

use kaer_core::{KaerError, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// What an export produced. Serialised into `job` events and tool results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JobResult {
    /// Main output file (or folder, for frame exports).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Every file written (frames, sidecars), main output first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathBuf>,
    /// Total bytes written.
    pub bytes: u64,
    /// MIME type of the main output (`inode/directory` for frame folders).
    pub mime: String,
    /// Output width in px.
    pub width: u32,
    /// Output height in px.
    pub height: u32,
    /// Frames encoded.
    pub frames: u32,
    /// Playback duration in seconds (0 for stills).
    pub duration_s: f64,
    /// Things the caller should know (e.g. "ffmpeg not found; exported GIF").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// MIME type for an output file extension (lower-case, without dot).
pub fn mime_for_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "apng" => "image/apng",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "json" => "application/json",
        "srt" => "application/x-subrip",
        _ => "application/octet-stream",
    }
}

/// Make `name` safe as a file stem: keeps letters, digits, `-`, `_`, `.` and
/// spaces (as `-`); never empty, never hidden, at most 80 chars.
pub fn safe_stem(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.trim().chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= 80 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.').to_string();
    if trimmed.is_empty() {
        "export".into()
    } else {
        trimmed
    }
}

fn candidate(dir: &Path, stem: &str, ext: &str, n: u32) -> PathBuf {
    let base = if n <= 1 { stem.to_string() } else { format!("{stem}-{n}") };
    if ext.is_empty() {
        dir.join(base)
    } else {
        dir.join(format!("{base}.{ext}"))
    }
}

/// First free path among `dir/stem.ext`, `dir/stem-2.ext`, `dir/stem-3.ext`, …
/// (`ext` empty = no extension, e.g. a frames folder). Does not create it; see
/// [`reserve_path`] when several exports may race for the same name.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let stem = safe_stem(stem);
    let mut n = 1;
    loop {
        let p = candidate(dir, &stem, ext, n);
        if !p.exists() || n == u32::MAX {
            return p;
        }
        n += 1;
    }
}

/// Like [`unique_path`] but atomically claims the name: creates an empty file
/// (or, when `ext` is empty, an empty directory). Creates `dir` if missing.
pub fn reserve_path(dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir).map_err(|e| io_err(e, dir))?;
    let stem = safe_stem(stem);
    for n in 1..10_000u32 {
        let p = candidate(dir, &stem, ext, n);
        let made = if ext.is_empty() { fs::create_dir(&p).map(|_| ()) } else { OpenOptions::new().write(true).create_new(true).open(&p).map(|_| ()) };
        match made {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(e, &p)),
        }
    }
    Err(KaerError::conflict(format!("no free name for {stem} in {}", dir.display())).with_hint("clean up the exports folder"))
}

/// I/O error with the path in the message.
pub(crate) fn io_err(e: io::Error, path: &Path) -> KaerError {
    let base = KaerError::from(e);
    let msg = format!("{}: {}", path.display(), base.message);
    KaerError { message: msg, ..base }.with_hint("check that the folder exists, is writable and has free space")
}

/// A file written next to its destination as `.<name>.part` and renamed into
/// place by [`PartialFile::commit`]. Dropped without commit → removed.
pub struct PartialFile {
    tmp: PathBuf,
    dest: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl PartialFile {
    /// Start writing `dest` (parent folders are created).
    pub fn create(dest: &Path) -> Result<Self> {
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| io_err(e, parent))?;
            }
        }
        let tmp = temp_sibling(dest);
        let file = File::create(&tmp).map_err(|e| io_err(e, &tmp))?;
        Ok(PartialFile { tmp, dest: dest.to_path_buf(), writer: Some(BufWriter::with_capacity(1 << 20, file)) })
    }

    /// Reserve the temporary path for a file another process writes (e.g.
    /// ffmpeg); nothing is created. Finish with [`PartialFile::commit_external`].
    pub fn external(dest: &Path) -> Result<Self> {
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| io_err(e, parent))?;
            }
        }
        Ok(PartialFile { tmp: temp_sibling(dest), dest: dest.to_path_buf(), writer: None })
    }

    /// The temporary path being written.
    pub fn temp_path(&self) -> &Path {
        &self.tmp
    }

    /// The buffered writer (present until commit).
    pub fn writer(&mut self) -> Result<&mut BufWriter<File>> {
        self.writer.as_mut().ok_or_else(|| KaerError::internal("output file already closed"))
    }

    /// Flush, close and move into place. Returns the final size in bytes.
    pub fn commit(mut self) -> Result<u64> {
        if let Some(mut w) = self.writer.take() {
            w.flush().map_err(|e| io_err(e, &self.tmp))?;
            let f = w.into_inner().map_err(|e| io_err(e.into_error(), &self.tmp))?;
            f.sync_all().ok();
        }
        Self::finish_rename(&self.tmp, &self.dest)
    }

    /// Commit a file that was written by someone else (e.g. ffmpeg) at
    /// [`PartialFile::temp_path`]. The internal writer is discarded.
    pub fn commit_external(mut self) -> Result<u64> {
        self.writer = None;
        Self::finish_rename(&self.tmp, &self.dest)
    }

    fn finish_rename(tmp: &Path, dest: &Path) -> Result<u64> {
        fs::rename(tmp, dest).map_err(|e| io_err(e, dest))?;
        let bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        Ok(bytes)
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        if self.tmp.exists() {
            self.writer = None;
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

/// `.<file name>.part` next to `dest`.
pub(crate) fn temp_sibling(dest: &Path) -> PathBuf {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "export".into());
    dest.with_file_name(format!(".{name}.part"))
}

/// Write `bytes` to `dest` atomically. Returns the byte count.
pub fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<u64> {
    let mut f = PartialFile::create(dest)?;
    f.writer()?.write_all(bytes).map_err(|e| io_err(e, dest))?;
    f.commit()
}

/// Remove `path` if it is an empty regular file (a [`reserve_path`] placeholder).
pub fn remove_if_empty_placeholder(path: &Path) {
    if let Ok(m) = fs::metadata(path) {
        if m.is_file() && m.len() == 0 {
            let _ = fs::remove_file(path);
        }
    }
}
