//! `PATH` for stdio servers. Apps launched from Finder/Dock get a minimal
//! `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), so `npx`, `uvx`, `bunx` or a
//! cargo-installed server would not be found. Before spawning, the hub gets a
//! `PATH` with the usual tool folders added (only those that exist).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Folders every Unix `PATH` should have.
const SYSTEM_DIRS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// Absolute tool folders added when they exist.
const ABSOLUTE_DIRS: &[&str] = &["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "/usr/local/sbin"];

/// Tool folders relative to the home folder.
const HOME_DIRS: &[&str] = &[".cargo/bin", ".local/bin", ".bun/bin", ".volta/bin", ".deno/bin"];

/// The process `PATH` with the usual tool folders added, or `None` when
/// nothing would change (or on Windows, where apps inherit the full `PATH`).
pub(crate) fn augmented_from_env() -> Option<String> {
    if !cfg!(unix) {
        return None;
    }
    let current = std::env::var_os("PATH");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(bin) = std::env::var_os("NVM_BIN").filter(|v| !v.is_empty()) {
        extra.push(PathBuf::from(bin));
    }
    if let Some(dir) = std::env::var_os("FNM_DIR").filter(|v| !v.is_empty()) {
        extra.push(PathBuf::from(dir).join("aliases/default/bin"));
    }
    augmented(current.as_deref().map(Path::new), home.as_deref(), &extra, &|p: &Path| p.is_dir())
}

/// Pure core of [`augmented_from_env`]: `current` PATH, the home folder,
/// extra candidate folders (from env), and an existence check.
///
/// Order: when `current` holds only system folders (a desktop-app PATH) the
/// tool folders go first, like a login shell; otherwise the person's order is
/// kept and missing tool folders are appended.
pub(crate) fn augmented(current: Option<&Path>, home: Option<&Path>, extra: &[PathBuf], exists: &dyn Fn(&Path) -> bool) -> Option<String> {
    let existing: Vec<PathBuf> = current.map(|p| std::env::split_paths(p.as_os_str()).filter(|d| !d.as_os_str().is_empty()).collect()).unwrap_or_default();
    let mut candidates: Vec<PathBuf> = ABSOLUTE_DIRS.iter().map(PathBuf::from).collect();
    if let Some(h) = home {
        candidates.extend(HOME_DIRS.iter().map(|d| h.join(d)));
        if let Some(nvm) = newest_nvm_bin(h, exists) {
            candidates.push(nvm);
        }
        for fnm in [".local/share/fnm/aliases/default/bin", "Library/Application Support/fnm/aliases/default/bin", ".fnm/aliases/default/bin"] {
            candidates.push(h.join(fnm));
        }
    }
    candidates.extend(extra.iter().cloned());
    let mut added: Vec<PathBuf> = Vec::new();
    for c in candidates {
        if !existing.contains(&c) && !added.contains(&c) && exists(&c) {
            added.push(c);
        }
    }
    let missing_system: Vec<PathBuf> = SYSTEM_DIRS.iter().map(PathBuf::from).filter(|d| !existing.contains(d)).collect();
    if added.is_empty() && (missing_system.is_empty() || !existing.is_empty()) {
        return None;
    }
    let minimal = existing.iter().all(|d| SYSTEM_DIRS.iter().any(|s| Path::new(s) == d));
    let mut all: Vec<PathBuf> = Vec::new();
    if minimal {
        all.extend(added);
        all.extend(existing);
    } else {
        all.extend(existing);
        all.extend(added);
    }
    if all.iter().all(|d| !SYSTEM_DIRS.iter().any(|s| Path::new(s) == d)) {
        all.extend(missing_system);
    }
    let joined: OsString = std::env::join_paths(all).ok()?;
    joined.into_string().ok()
}

/// `~/.nvm/versions/node/<newest>/bin` when nvm is installed.
fn newest_nvm_bin(home: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let root = home.join(".nvm/versions/node");
    if !exists(&root) {
        return None;
    }
    let mut best: Option<((u64, u64, u64), PathBuf)> = None;
    for entry in std::fs::read_dir(&root).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(version) = parse_version(&name) else { continue };
        if best.as_ref().map(|(v, _)| version > *v).unwrap_or(true) {
            best = Some((version, entry.path().join("bin")));
        }
    }
    best.map(|(_, p)| p)
}

/// `v20.11.1` → (20, 11, 1).
fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut parts = s.trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn yes(set: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p: &Path| set.iter().any(|s| Path::new(s) == p)
    }

    #[test]
    fn desktop_path_gets_tool_dirs_first() {
        let exists = yes(&["/opt/homebrew/bin", "/home/me/.cargo/bin"]);
        let out = augmented(Some(Path::new("/usr/bin:/bin:/usr/sbin:/sbin")), Some(Path::new("/home/me")), &[], &exists).unwrap();
        assert_eq!(out, "/opt/homebrew/bin:/home/me/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin");
    }

    #[test]
    fn shell_path_keeps_order_and_appends() {
        let exists = yes(&["/opt/homebrew/bin", "/home/me/.bun/bin"]);
        let out = augmented(Some(Path::new("/opt/homebrew/bin:/usr/bin:/bin")), Some(Path::new("/home/me")), &[], &exists).unwrap();
        assert_eq!(out, "/opt/homebrew/bin:/usr/bin:/bin:/home/me/.bun/bin");
    }

    #[test]
    fn nothing_to_add_is_none() {
        let exists = yes(&["/opt/homebrew/bin"]);
        assert_eq!(augmented(Some(Path::new("/opt/homebrew/bin:/usr/bin")), None, &[], &exists), None);
    }

    #[test]
    fn empty_path_gets_system_dirs() {
        let exists = yes(&[]);
        let out = augmented(None, None, &[], &exists).unwrap();
        assert_eq!(out, "/usr/bin:/bin:/usr/sbin:/sbin");
    }

    #[test]
    fn extra_dirs_and_versions() {
        let exists = yes(&["/n/bin"]);
        let out = augmented(Some(Path::new("/usr/bin")), None, &[PathBuf::from("/n/bin")], &exists).unwrap();
        assert_eq!(out, "/n/bin:/usr/bin");
        assert_eq!(parse_version("v20.11.1"), Some((20, 11, 1)));
        assert_eq!(parse_version("18"), Some((18, 0, 0)));
        assert_eq!(parse_version("lts"), None);
    }
}
