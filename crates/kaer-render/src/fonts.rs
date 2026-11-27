//! System font database, loaded once per process and shared by every
//! [`crate::Renderer`] (and through [`crate::Renderer::fontdb`] by anything
//! else that lays out text, such as SVG import).
//!
//! Generic CSS families (`sans-serif`, `serif`, `monospace`) are pointed at the
//! first installed family from a list of common, metric-friendly choices, so the
//! same SVG looks alike on macOS, Windows and Linux.

use resvg::usvg::fontdb::Database;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

const SANS: &[&str] = &[
    "Inter",
    "Helvetica Neue",
    "Helvetica",
    "Arial",
    "DejaVu Sans",
    "Liberation Sans",
    "Noto Sans",
    "Roboto",
    "Segoe UI",
    "Ubuntu",
    "Cantarell",
];
const SERIF: &[&str] = &["Times New Roman", "Times", "Georgia", "DejaVu Serif", "Liberation Serif", "Noto Serif"];
const MONO: &[&str] = &["Menlo", "SF Mono", "Consolas", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Courier New", "Courier"];

/// The system fonts with generic families configured, and the family used for
/// `sans-serif` (also the default family). Loaded on first use (scanning the
/// font folders takes ~100–300 ms), then shared for the life of the process.
pub(crate) fn system_fonts() -> &'static (Arc<Database>, String) {
    static FONTS: OnceLock<(Arc<Database>, String)> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        let sans = configure_generics(&mut db);
        (Arc::new(db), sans)
    })
}

/// Point the generic families at installed fonts; returns the sans-serif family.
fn configure_generics(db: &mut Database) -> String {
    let mut names: Vec<String> = db.faces().flat_map(|f| f.families.iter().map(|(n, _)| n.clone())).collect();
    names.sort();
    names.dedup();
    let lower: HashSet<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let pick = |list: &[&str]| -> Option<String> { list.iter().find(|n| lower.contains(&n.to_ascii_lowercase())).map(|s| s.to_string()) };
    // Any installed family (alphabetically first, so the choice is stable) beats none.
    let any = names.first().cloned();
    let sans = pick(SANS).or_else(|| any.clone()).unwrap_or_else(|| "Arial".to_string());
    let serif = pick(SERIF).unwrap_or_else(|| sans.clone());
    let mono = pick(MONO).unwrap_or_else(|| sans.clone());
    db.set_sans_serif_family(sans.clone());
    db.set_serif_family(serif);
    db.set_monospace_family(mono);
    sans
}
