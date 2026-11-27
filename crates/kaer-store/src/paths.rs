//! Project output folders, safe and unique file names, and containment checks
//! for serving files.

use crate::util::io_err;
use kaer_core::Result;
use std::fs;
use std::path::{Path, PathBuf};

/// Export outputs folder name inside a project.
pub const EXPORTS_DIR: &str = "exports";
/// Saved renders folder name inside a project.
pub const RENDERS_DIR: &str = "renders";
/// Project skills folder name inside a project.
pub const PROJECT_SKILLS_DIR: &str = "skills";
/// Longest file name `safe_file_name` produces, in bytes.
pub const MAX_NAME_BYTES: usize = 120;

/// `<project>/exports`, created if missing.
pub fn exports_dir(project_dir: &Path) -> Result<PathBuf> {
    ensure(project_dir.join(EXPORTS_DIR))
}

/// `<project>/renders`, created if missing.
pub fn renders_dir(project_dir: &Path) -> Result<PathBuf> {
    ensure(project_dir.join(RENDERS_DIR))
}

fn ensure(dir: PathBuf) -> Result<PathBuf> {
    fs::create_dir_all(&dir).map_err(|e| io_err(e, &dir))?;
    Ok(dir)
}

/// A file name that is safe on every OS: no separators, control or reserved
/// characters, no leading/trailing dots or spaces, not a Windows device name,
/// at most [`MAX_NAME_BYTES`] bytes (extension kept). Never empty.
pub fn safe_file_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    s = s.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if s.is_empty() {
        return "file".to_string();
    }
    if is_windows_reserved(&s) {
        s.insert(0, '_');
    }
    truncate_keep_ext(&s, MAX_NAME_BYTES)
}

fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
}

/// Cut `name` to at most `max` bytes on a char boundary, keeping a short extension.
fn truncate_keep_ext(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    let ext = if ext.len() <= 16 { ext } else { "" };
    let room = max.saturating_sub(ext.len());
    let mut end = room.min(stem.len());
    while end > 0 && !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", stem[..end].trim_end(), ext)
}

/// `("clip", ".mp4")` for `clip.mp4`; dot-files and names without a dot have no extension.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// `dir/<safe name>`, or `dir/<stem>-2.<ext>`, `-3`, … — the first path that does
/// not exist yet.
pub fn unique_file_path(dir: &Path, name: &str) -> PathBuf {
    let name = safe_file_name(name);
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = split_ext(&name);
    let mut i = 2u64;
    loop {
        let cand = dir.join(format!("{stem}-{i}{ext}"));
        if !cand.exists() {
            return cand;
        }
        i += 1;
    }
}

/// True when `path` exists and, after resolving symlinks and `..`, lies inside
/// `root` (or is `root`). Use before serving any file.
pub fn is_inside(root: &Path, path: &Path) -> bool {
    let (Ok(root), Ok(path)) = (fs::canonicalize(root), fs::canonicalize(path)) else {
        return false;
    };
    path.starts_with(&root)
}

/// True when `path` is a regular file (after following symlinks) inside `root`.
pub fn is_servable_file(root: &Path, path: &Path) -> bool {
    is_inside(root, path) && fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a/b\\c:d*e?.png"), "a_b_c_d_e_.png");
        assert_eq!(safe_file_name("  ..hidden.. "), "hidden");
        assert_eq!(safe_file_name(""), "file");
        assert_eq!(safe_file_name("..."), "file");
        assert_eq!(safe_file_name("con.txt"), "_con.txt");
        assert_eq!(safe_file_name("COM1"), "_COM1");
        assert_eq!(safe_file_name("console.txt"), "console.txt");
        let long = format!("{}.mp4", "é".repeat(200));
        let s = safe_file_name(&long);
        assert!(s.len() <= MAX_NAME_BYTES);
        assert!(s.ends_with(".mp4"));
        assert_eq!(safe_file_name("line\nbreak"), "line_break");
    }

    #[test]
    fn unique_paths() {
        let d = tempfile::tempdir().unwrap();
        let a = unique_file_path(d.path(), "shot.mp4");
        assert_eq!(a, d.path().join("shot.mp4"));
        fs::write(&a, b"x").unwrap();
        let b = unique_file_path(d.path(), "shot.mp4");
        assert_eq!(b, d.path().join("shot-2.mp4"));
        fs::write(&b, b"x").unwrap();
        assert_eq!(unique_file_path(d.path(), "shot.mp4"), d.path().join("shot-3.mp4"));
        fs::write(d.path().join("frames"), b"x").unwrap();
        assert_eq!(unique_file_path(d.path(), "frames"), d.path().join("frames-2"));
    }

    #[test]
    fn containment() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("ws");
        let proj = root.join("p");
        let ex = exports_dir(&proj).unwrap();
        assert!(renders_dir(&proj).unwrap().is_dir());
        let f = ex.join("a.png");
        fs::write(&f, b"x").unwrap();
        let outside = d.path().join("secret.txt");
        fs::write(&outside, b"x").unwrap();
        assert!(is_inside(&root, &f));
        assert!(is_servable_file(&root, &f));
        assert!(!is_servable_file(&root, &ex));
        assert!(is_inside(&root, &ex.join("..").join("..")));
        assert!(!is_inside(&root, &ex.join("../../../secret.txt")));
        assert!(!is_inside(&root, &outside));
        assert!(!is_inside(&root, &root.join("missing.png")));
        #[cfg(unix)]
        {
            let link = ex.join("link.txt");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(!is_inside(&root, &link));
        }
    }
}
