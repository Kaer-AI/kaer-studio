//! Content-addressed asset files: `<project>/assets/ab/<hash>`.
//!
//! The hash is the first 32 lowercase hex chars of the blake3 digest. Files are
//! written once (temp + rename) and never modified, so a hash always names the
//! same bytes. Reads go through an LRU cache bounded by a byte budget.
//!
//! `import_path` never reads from Kaer's private folders (see [`PrivateRoots`]).

use crate::util::{atomic_write, io_err, Sync};
use kaer_core::{now_ms, AssetHash, AssetKind, AssetMeta, KaerError, Result};
use lru::LruCache;
use parking_lot::Mutex;
use std::ffi::OsStr;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Default read-cache budget: 256 MB.
pub const DEFAULT_CACHE_BYTES: usize = 256 * 1024 * 1024;
/// Default largest file `import_path` accepts: 512 MB.
pub const DEFAULT_IMPORT_CAP: u64 = 512 * 1024 * 1024;
/// Length of an asset hash in hex chars.
pub const HASH_LEN: usize = 32;

/// Tunables for an [`AssetStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetLimits {
    /// Byte budget of the read cache. 0 disables caching.
    pub cache_bytes: usize,
    /// Largest file accepted by `import_path`, in bytes.
    pub import_cap: u64,
    /// Folders `import_path` refuses to read from.
    pub private: PrivateRoots,
}

impl Default for AssetLimits {
    fn default() -> Self {
        AssetLimits { cache_bytes: DEFAULT_CACHE_BYTES, import_cap: DEFAULT_IMPORT_CAP, private: PrivateRoots::default() }
    }
}

impl AssetLimits {
    /// These limits with `private` as the folders imports may not read.
    pub fn with_private(self, private: PrivateRoots) -> Self {
        AssetLimits { private, ..self }
    }
}

/// Folders that hold Kaer's secrets, which `import_path` refuses to read
/// however the path is spelled (symlinks and `..` are resolved first): the
/// workspace's `.kaer` folder (server token) and the per-user config folder
/// (API keys, launch keys). Kaer's default per-user config folder is always
/// refused, even when none are given.
///
/// A small `Copy` handle: each distinct set of folders is interned once for
/// the life of the process, so the options carrying it stay `Copy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrivateRoots(&'static [PathBuf]);

impl PrivateRoots {
    /// Roots for `dirs`; relative ones resolve against the current dir.
    pub fn new<I: IntoIterator<Item = PathBuf>>(dirs: I) -> PrivateRoots {
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !d.as_os_str().is_empty()).map(absolute).collect();
        if dirs.is_empty() {
            return PrivateRoots::default();
        }
        static INTERNED: OnceLock<Mutex<Vec<&'static [PathBuf]>>> = OnceLock::new();
        let mut known = INTERNED.get_or_init(Default::default).lock();
        if let Some(hit) = known.iter().copied().find(|k| k[..] == dirs[..]) {
            return PrivateRoots(hit);
        }
        let leaked: &'static [PathBuf] = Box::leak(dirs.into_boxed_slice());
        known.push(leaked);
        PrivateRoots(leaked)
    }

    /// The folders given (without the default config folder).
    pub fn paths(&self) -> &'static [PathBuf] {
        self.0
    }

    /// The private folder holding `real` (a canonical path), if any.
    pub fn containing(&self, real: &Path) -> Option<PathBuf> {
        let default = crate::config::ConfigDir::default_path().ok().filter(|p| p.is_absolute());
        self.0.iter().cloned().chain(default).find(|root| {
            let root = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            is_under(real, &root)
        })
    }
}

fn absolute(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        return p;
    }
    std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
}

/// True when `path` is `root` or below it, comparing whole components (case
/// folded on macOS and Windows, whose disks usually ignore case).
fn is_under(path: &Path, root: &Path) -> bool {
    if !root.is_absolute() {
        return false;
    }
    let same = |a: &OsStr, b: &OsStr| {
        if cfg!(any(target_os = "macos", windows)) {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        } else {
            a == b
        }
    };
    let mut parts = path.components();
    root.components().all(|r| parts.next().is_some_and(|p| same(p.as_os_str(), r.as_os_str())))
}

fn private_path(path: &Path, root: &Path) -> KaerError {
    KaerError::denied(format!("{} is inside Kaer's private folder {}, which holds tokens and keys", path.display(), root.display()))
        .with_hint("import media from your own folders; .kaer and Kaer's config folder are never imported")
}

/// What probing a byte buffer found out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// Asset kind (Image, Audio, Video or File).
    pub kind: AssetKind,
    /// Best-known MIME type.
    pub mime: String,
    /// Pixel width (images).
    pub width: Option<u32>,
    /// Pixel height (images).
    pub height: Option<u32>,
    /// Length in ms (WAV audio).
    pub duration_ms: Option<u64>,
}

/// LRU of asset bytes bounded by total size.
struct ByteCache {
    lru: LruCache<AssetHash, Arc<Vec<u8>>>,
    bytes: usize,
    budget: usize,
}

impl ByteCache {
    fn get(&mut self, hash: &str) -> Option<Arc<Vec<u8>>> {
        self.lru.get(hash).cloned()
    }

    fn insert(&mut self, hash: AssetHash, data: Arc<Vec<u8>>) {
        let len = data.len();
        if len > self.budget {
            return;
        }
        if let Some(old) = self.lru.put(hash, data) {
            self.bytes -= old.len();
        }
        self.bytes += len;
        while self.bytes > self.budget {
            match self.lru.pop_lru() {
                Some((_, v)) => self.bytes -= v.len(),
                None => break,
            }
        }
    }
}

/// Content-addressed file store for one project.
pub struct AssetStore {
    root: PathBuf,
    cache: Mutex<ByteCache>,
    import_cap: u64,
    private: PrivateRoots,
}

impl std::fmt::Debug for AssetStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetStore").field("root", &self.root).finish()
    }
}

/// blake3 of `bytes`, first 32 lowercase hex chars.
pub fn hash_bytes(bytes: &[u8]) -> AssetHash {
    let h = blake3::hash(bytes);
    let mut s = h.to_hex().to_string();
    s.truncate(HASH_LEN);
    s
}

/// True for exactly 32 lowercase hex chars (safe to use as a path component).
pub fn is_valid_hash(hash: &str) -> bool {
    hash.len() == HASH_LEN && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn bad_hash(hash: &str) -> KaerError {
    KaerError::invalid(format!("\"{hash}\" is not an asset hash")).with_hint("asset hashes are 32 lowercase hex characters")
}

impl AssetStore {
    /// Open (creating) the store rooted at `root` (normally `<project>/assets`).
    pub fn new(root: impl Into<PathBuf>, limits: AssetLimits) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|e| io_err(e, &root))?;
        let cache = ByteCache { lru: LruCache::unbounded(), bytes: 0, budget: limits.cache_bytes };
        Ok(AssetStore { root, cache: Mutex::new(cache), import_cap: limits.import_cap, private: limits.private })
    }

    /// The store's root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where `hash` lives (or would live). `None` for a malformed hash.
    pub fn file_path(&self, hash: &str) -> Option<PathBuf> {
        if !is_valid_hash(hash) {
            return None;
        }
        Some(self.root.join(&hash[..2]).join(hash))
    }

    /// Path of an existing asset file; `None` when the hash is malformed or absent.
    pub fn path_of(&self, hash: &str) -> Option<PathBuf> {
        self.file_path(hash).filter(|p| p.is_file())
    }

    /// True when the asset file exists.
    pub fn contains(&self, hash: &str) -> bool {
        self.path_of(hash).is_some()
    }

    /// Store `bytes` (once; dedupes by content) and describe them. `name` is the
    /// display name (its extension helps MIME detection); `mime_hint` wins over
    /// the extension unless the bytes are a recognised image.
    pub fn put_bytes(&self, bytes: &[u8], name: &str, mime_hint: Option<&str>) -> Result<AssetMeta> {
        let hash = hash_bytes(bytes);
        self.write_once(&hash, bytes, Sync::Durable)?;
        let p = probe(bytes, name, mime_hint);
        Ok(AssetMeta {
            hash,
            kind: p.kind,
            mime: p.mime,
            name: name.to_string(),
            size: bytes.len() as u64,
            width: p.width,
            height: p.height,
            duration_ms: p.duration_ms,
            source: None,
            created: now_ms(),
        })
    }

    /// Store many small buffers of a known kind/MIME (paint tiles) without probing
    /// or fsyncing each file. Returns their hashes in input order.
    pub fn put_many<B: AsRef<[u8]>>(&self, items: &[B]) -> Result<Vec<AssetHash>> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let bytes = item.as_ref();
            let hash = hash_bytes(bytes);
            self.write_once(&hash, bytes, Sync::Lazy)?;
            out.push(hash);
        }
        Ok(out)
    }

    /// Bytes of `hash`, from the cache or disk. `Ok(None)` when absent.
    pub fn get_bytes(&self, hash: &str) -> Result<Option<Arc<Vec<u8>>>> {
        let path = self.file_path(hash).ok_or_else(|| bad_hash(hash))?;
        if let Some(hit) = self.cache.lock().get(hash) {
            return Ok(Some(hit));
        }
        let data = match fs::read(&path) {
            Ok(d) => Arc::new(d),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(e, &path)),
        };
        self.cache.lock().insert(hash.to_string(), data.clone());
        Ok(Some(data))
    }

    /// Import a regular file from disk (at most the import cap). The meta's
    /// `source` is `import:<path>`. Refused (permission denied) when the file,
    /// after following symlinks, lies in a [`PrivateRoots`] folder; callers
    /// add the argument name with `.at(..)`. `name` is only what the asset is
    /// called: its kind comes from the bytes and the file's own name.
    pub fn import_path(&self, path: &Path, name: Option<&str>) -> Result<AssetMeta> {
        self.import_path_if(path, name, |_, _| Ok(()))
    }

    /// [`import_path`](Self::import_path) that stores nothing unless `accept`
    /// takes what the file is (its [`Probe`] and file name). The private-folder
    /// check runs first, so a refused private path is always "denied".
    pub fn import_path_if(&self, path: &Path, name: Option<&str>, accept: impl FnOnce(&Probe, &str) -> Result<()>) -> Result<AssetMeta> {
        let real = fs::canonicalize(path).map_err(|e| io_err(e, path))?;
        if let Some(root) = self.private.containing(&real) {
            return Err(private_path(path, &root));
        }
        let bytes = self.read_import(&real, path)?;
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let found = probe(&bytes, &file_name, None);
        accept(&found, &file_name)?;
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or(&file_name);
        let mut meta = self.put_bytes(&bytes, name, Some(&found.mime))?;
        meta.source = Some(format!("import:{}", path.display()));
        Ok(meta)
    }

    /// Number of cached entries and their total bytes.
    pub fn cache_usage(&self) -> (usize, usize) {
        let c = self.cache.lock();
        (c.lru.len(), c.bytes)
    }

    /// Read `real` (the checked, canonical path); errors name `path`.
    fn read_import(&self, real: &Path, path: &Path) -> Result<Vec<u8>> {
        let md = fs::metadata(real).map_err(|e| io_err(e, path))?;
        if !md.is_file() {
            return Err(KaerError::invalid(format!("{} is not a regular file", path.display())).with_hint("import a single image or audio file"));
        }
        if md.len() > self.import_cap {
            return Err(KaerError::invalid(format!("{} is {} bytes, over the {} byte import limit", path.display(), md.len(), self.import_cap)));
        }
        let f = fs::File::open(real).map_err(|e| io_err(e, path))?;
        let mut bytes = Vec::with_capacity(md.len() as usize);
        // Guard against files that grow while we read them.
        f.take(self.import_cap + 1).read_to_end(&mut bytes).map_err(|e| io_err(e, path))?;
        if bytes.len() as u64 > self.import_cap {
            return Err(KaerError::invalid(format!("{} is over the {} byte import limit", path.display(), self.import_cap)));
        }
        Ok(bytes)
    }

    fn write_once(&self, hash: &str, bytes: &[u8], sync: Sync) -> Result<()> {
        let path = self.file_path(hash).ok_or_else(|| bad_hash(hash))?;
        if let Ok(md) = fs::metadata(&path) {
            if md.is_file() && md.len() == bytes.len() as u64 {
                return Ok(());
            }
        }
        atomic_write(&path, bytes, false, sync)
    }
}

/// Classify `bytes`: images by content (header only), audio/video by MIME or
/// extension, everything else as `File`.
pub fn probe(bytes: &[u8], name: &str, mime_hint: Option<&str>) -> Probe {
    if let Some(p) = probe_image(bytes) {
        return p;
    }
    let mut mime = pick_mime(name, mime_hint);
    if mime == "application/octet-stream" {
        // No hint and no telling extension (a name like "Theme"): go by the bytes.
        if let Some(m) = sniff_media(bytes) {
            mime = m.to_string();
        }
    }
    let kind = kind_for_mime(&mime);
    let duration_ms = if kind == AssetKind::Audio { wav_duration_ms(bytes) } else { None };
    Probe { kind, mime, width: None, height: None, duration_ms }
}

fn probe_image(bytes: &[u8]) -> Option<Probe> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let format = reader.format()?;
    let (w, h) = reader.into_dimensions().ok()?;
    Some(Probe { kind: AssetKind::Image, mime: format.to_mime_type().to_string(), width: Some(w), height: Some(h), duration_ms: None })
}

/// Audio or video MIME type from a file's first bytes (magic numbers), if any.
fn sniff_media(b: &[u8]) -> Option<&'static str> {
    let at = |i: usize, sig: &[u8]| b.len() >= i + sig.len() && &b[i..i + sig.len()] == sig;
    if at(0, b"RIFF") && at(8, b"WAVE") {
        return Some("audio/wav");
    }
    if at(0, b"OggS") {
        return Some("audio/ogg");
    }
    if at(0, b"fLaC") {
        return Some("audio/flac");
    }
    if at(0, b"ID3") || (b.len() >= 2 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0 && b[1] & 0x06 != 0) {
        return Some("audio/mpeg");
    }
    if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some("video/webm");
    }
    if at(4, b"ftyp") {
        return Some(if at(8, b"M4A ") || at(8, b"M4B ") { "audio/mp4" } else if at(8, b"qt  ") { "video/quicktime" } else { "video/mp4" });
    }
    None
}

fn pick_mime(name: &str, hint: Option<&str>) -> String {
    let hint = hint.map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty() && h != "application/octet-stream");
    if let Some(h) = hint {
        return h;
    }
    mime_guess::from_path(name).first_raw().unwrap_or("application/octet-stream").to_string()
}

fn kind_for_mime(mime: &str) -> AssetKind {
    if mime.starts_with("audio/") {
        AssetKind::Audio
    } else if mime.starts_with("video/") {
        AssetKind::Video
    } else if mime.starts_with("image/") {
        AssetKind::Image
    } else {
        AssetKind::File
    }
}

/// Duration of a RIFF/WAVE buffer from its `fmt ` byte rate and `data` size.
pub fn wav_duration_ms(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut byte_rate: Option<u32> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body = pos + 8;
        if id == b"fmt " && size >= 12 && body + 12 <= bytes.len() {
            byte_rate = Some(u32::from_le_bytes([bytes[body + 8], bytes[body + 9], bytes[body + 10], bytes[body + 11]]));
        } else if id == b"data" {
            let rate = byte_rate.filter(|r| *r > 0)?;
            // Streams sometimes write 0 or 0xFFFFFFFF; fall back to what is present.
            let avail = bytes.len() - body;
            let len = if size == 0 || size > avail { avail } else { size };
            return Some(len as u64 * 1000 / rate as u64);
        }
        pos = body.checked_add(size)?.checked_add(size & 1)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn wav(seconds_ms: u32) -> Vec<u8> {
        let rate = 8000u32;
        let data_len = rate * seconds_ms / 1000; // 8-bit mono
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&8u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.resize(v.len() + data_len as usize, 128);
        v
    }

    fn store(cache: usize) -> (tempfile::TempDir, AssetStore) {
        let dir = tempfile::tempdir().unwrap();
        let s = AssetStore::new(dir.path().join("assets"), AssetLimits { cache_bytes: cache, import_cap: 1024 * 1024, ..AssetLimits::default() }).unwrap();
        (dir, s)
    }

    #[test]
    fn hash_shape() {
        let h = hash_bytes(b"hello");
        assert!(is_valid_hash(&h));
        assert!(!is_valid_hash("../etc/passwd0000000000000000000"));
        assert!(!is_valid_hash(&h.to_uppercase()));
    }

    #[test]
    fn put_dedupes_and_probes_png() {
        let (_d, s) = store(1 << 20);
        let bytes = png(40, 30);
        let a = s.put_bytes(&bytes, "ref.png", None).unwrap();
        let b = s.put_bytes(&bytes, "copy.bin", Some("application/octet-stream")).unwrap();
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.kind, AssetKind::Image);
        assert_eq!(a.mime, "image/png");
        assert_eq!((a.width, a.height), (Some(40), Some(30)));
        let path = s.path_of(&a.hash).unwrap();
        assert!(path.starts_with(s.root().join(&a.hash[..2])));
        let files: usize = fs::read_dir(s.root().join(&a.hash[..2])).unwrap().count();
        assert_eq!(files, 1);
        assert_eq!(*s.get_bytes(&a.hash).unwrap().unwrap(), bytes);
    }

    #[test]
    fn audio_and_files() {
        let (_d, s) = store(1 << 20);
        let m = s.put_bytes(&wav(1500), "line.wav", None).unwrap();
        assert_eq!(m.kind, AssetKind::Audio);
        assert_eq!(m.duration_ms, Some(1500));
        let m = s.put_bytes(b"ID3 not really", "theme.mp3", None).unwrap();
        assert_eq!(m.kind, AssetKind::Audio);
        assert_eq!(m.duration_ms, None);
        let m = s.put_bytes(b"hello", "notes.txt", None).unwrap();
        assert_eq!(m.kind, AssetKind::File);
        let m = s.put_bytes(b"\0\0", "clip", Some("video/mp4")).unwrap();
        assert_eq!(m.kind, AssetKind::Video);
    }

    #[test]
    fn missing_and_malformed() {
        let (_d, s) = store(1 << 20);
        assert!(s.get_bytes(&hash_bytes(b"nope")).unwrap().is_none());
        assert!(s.get_bytes("../../x").is_err());
        assert!(s.path_of("zz").is_none());
    }

    #[test]
    fn lru_respects_budget() {
        let (_d, s) = store(250);
        let hashes = s.put_many(&[vec![1u8; 100], vec![2u8; 100], vec![3u8; 100], vec![4u8; 1000]]).unwrap();
        for h in &hashes {
            assert!(s.get_bytes(h).unwrap().is_some());
        }
        let (n, bytes) = s.cache_usage();
        assert!(bytes <= 250, "cache holds {bytes} bytes");
        assert_eq!(n, 2);
        // Most recent small entries stay cached; touching the older one keeps it.
        s.get_bytes(&hashes[1]).unwrap();
        s.get_bytes(&hashes[0]).unwrap();
        assert_eq!(s.cache_usage(), (2, 200));
    }

    #[test]
    fn put_many_is_stable() {
        let (_d, s) = store(0);
        let a = s.put_many(&[b"a".as_slice(), b"b".as_slice(), b"a".as_slice()]).unwrap();
        assert_eq!(a[0], a[2]);
        assert_ne!(a[0], a[1]);
        assert_eq!(s.cache_usage(), (0, 0));
        assert_eq!(&**s.get_bytes(&a[1]).unwrap().unwrap(), b"b");
    }

    #[test]
    fn import_path_rules() {
        let (d, s) = store(1 << 20);
        let p = d.path().join("pic.png");
        fs::write(&p, png(8, 8)).unwrap();
        let m = s.import_path(&p, None).unwrap();
        assert_eq!(m.name, "pic.png");
        assert_eq!(m.source.as_deref(), Some(format!("import:{}", p.display()).as_str()));
        assert!(s.import_path(d.path(), None).is_err());
        let big = d.path().join("big.bin");
        fs::write(&big, vec![0u8; 1024 * 1024 + 1]).unwrap();
        let e = s.import_path(&big, None).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::InvalidArgument);
        assert!(s.import_path(&d.path().join("missing.png"), None).is_err());
    }

    #[test]
    fn kinds_come_from_the_bytes_and_the_files_own_name() {
        let (d, s) = store(1 << 20);
        // A display name without an extension does not hide what the file is.
        let p = d.path().join("theme.wav");
        fs::write(&p, wav(500)).unwrap();
        let m = s.import_path(&p, Some("Firefly theme")).unwrap();
        assert_eq!((m.kind, m.mime.as_str(), m.name.as_str(), m.duration_ms), (AssetKind::Audio, "audio/wav", "Firefly theme", Some(500)));
        // No telling extension: the first bytes decide.
        let cases: [(Vec<u8>, &str); 8] = [
            (wav(100), "audio/wav"),
            (b"OggS\0\x02rest".to_vec(), "audio/ogg"),
            (b"fLaC\0\0\0\x22".to_vec(), "audio/flac"),
            (b"ID3\x04\0\0\0\0\0\0".to_vec(), "audio/mpeg"),
            (b"\0\0\0\x20ftypM4A \0\0\0\0".to_vec(), "audio/mp4"),
            (b"\0\0\0\x20ftypisom\0\0\0\0".to_vec(), "video/mp4"),
            (vec![0x1A, 0x45, 0xDF, 0xA3, 0, 0], "video/webm"),
            (b"plain text".to_vec(), "application/octet-stream"),
        ];
        for (bytes, mime) in cases {
            assert_eq!(probe(&bytes, "untitled", None).mime, mime);
        }
        // An extension or a hint still wins over sniffing; images are always by content.
        assert_eq!(probe(&wav(10), "clip.mp3", None).mime, "audio/mpeg");
        assert_eq!(probe(&png(2, 2), "voice.wav", None).mime, "image/png");
        // A refused import stores nothing.
        let txt = d.path().join("notes.txt");
        fs::write(&txt, b"hello").unwrap();
        let e = s.import_path_if(&txt, Some("Notes"), |p, file| Err(KaerError::invalid(format!("{file} is {}", p.mime)))).unwrap_err();
        assert_eq!(e.message, "notes.txt is text/plain");
        assert!(!s.file_path(&hash_bytes(b"hello")).unwrap().exists());
        assert!(s.import_path_if(&txt, None, |_, _| Ok(())).is_ok());
        assert!(s.file_path(&hash_bytes(b"hello")).unwrap().exists());
    }

    /// A store whose imports may not read `<d>/ws/.kaer` or `<d>/cfg`, with a
    /// server file and a secrets file in them.
    fn guarded() -> (tempfile::TempDir, AssetStore, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let (kaer, cfg) = (d.path().join("ws").join(".kaer"), d.path().join("cfg"));
        fs::create_dir_all(&kaer).unwrap();
        fs::create_dir_all(&cfg).unwrap();
        let (server, secrets) = (kaer.join("server.json"), cfg.join("secrets.json"));
        fs::write(&server, br#"{"token":"t0p"}"#).unwrap();
        fs::write(&secrets, br#"{"anthropic":"sk"}"#).unwrap();
        let limits = AssetLimits::default().with_private(PrivateRoots::new([kaer, cfg]));
        let s = AssetStore::new(d.path().join("ws").join("p").join("assets"), limits).unwrap();
        (d, s, server, secrets)
    }

    fn assert_private(s: &AssetStore, path: &Path) {
        let e = s.import_path(path, None).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::Denied, "{}: {e}", path.display());
        assert!(e.message.contains("private folder"), "{e}");
        assert!(e.hint.is_some());
    }

    #[test]
    fn imports_refuse_private_folders() {
        let (d, s, server, secrets) = guarded();
        assert_private(&s, &server);
        assert_private(&s, &secrets);
        // `..` spellings resolve before the check.
        assert_private(&s, &d.path().join("ws").join("p").join("..").join(".kaer").join("server.json"));
        // Nothing was stored.
        assert_eq!(fs::read_dir(s.root()).unwrap().count(), 0);
        // Ordinary media next to the workspace still imports.
        let wav_path = d.path().join("theme.wav");
        fs::write(&wav_path, wav(500)).unwrap();
        let m = s.import_path(&wav_path, None).unwrap();
        assert_eq!((m.kind, m.duration_ms), (AssetKind::Audio, Some(500)));
        let pic = d.path().join("ws").join("ref.png");
        fs::write(&pic, png(4, 4)).unwrap();
        assert_eq!(s.import_path(&pic, None).unwrap().kind, AssetKind::Image);
    }

    #[cfg(unix)]
    #[test]
    fn imports_follow_symlinks_before_the_check() {
        use std::os::unix::fs::symlink;
        let (d, s, server, secrets) = guarded();
        let media = d.path().join("media");
        fs::create_dir_all(&media).unwrap();
        symlink(&server, media.join("theme.wav")).unwrap();
        symlink(&secrets, media.join("ref.png")).unwrap();
        symlink(server.parent().unwrap(), media.join("dir")).unwrap();
        assert_private(&s, &media.join("theme.wav"));
        assert_private(&s, &media.join("ref.png"));
        assert_private(&s, &media.join("dir").join("server.json"));
        // A link to ordinary media is fine and keeps the name it was given.
        let real = d.path().join("real.wav");
        fs::write(&real, wav(200)).unwrap();
        symlink(&real, media.join("line.wav")).unwrap();
        let m = s.import_path(&media.join("line.wav"), None).unwrap();
        assert_eq!(m.name, "line.wav");
        assert_eq!(m.source.as_deref(), Some(format!("import:{}", media.join("line.wav").display()).as_str()));
    }

    #[test]
    fn private_roots_are_interned_and_whole_components() {
        let a = PrivateRoots::new([PathBuf::from("/x/.kaer"), PathBuf::from("/y/cfg")]);
        let b = PrivateRoots::new([PathBuf::from("/x/.kaer"), PathBuf::from("/y/cfg")]);
        assert_eq!(a, b);
        assert!(std::ptr::eq(a.paths(), b.paths()));
        assert_eq!(PrivateRoots::new(Vec::new()), PrivateRoots::default());
        assert!(PrivateRoots::new([PathBuf::from("rel")]).paths()[0].is_absolute());
        assert!(is_under(Path::new("/x/.kaer/server.json"), Path::new("/x/.kaer")));
        assert!(is_under(Path::new("/x/.kaer"), Path::new("/x/.kaer")));
        assert!(!is_under(Path::new("/x/.kaer2/server.json"), Path::new("/x/.kaer")));
        assert!(!is_under(Path::new("/x"), Path::new("/x/.kaer")));
        assert!(!is_under(Path::new("/x/a"), Path::new("")));
        assert_eq!(is_under(Path::new("/X/.KAER/server.json"), Path::new("/x/.kaer")), cfg!(any(target_os = "macos", windows)));
    }

    #[test]
    fn wav_rejects_garbage() {
        assert_eq!(wav_duration_ms(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(wav_duration_ms(b"nope"), None);
        let mut w = wav(1000);
        w.truncate(60);
        assert!(wav_duration_ms(&w).unwrap() < 1000);
    }
}
