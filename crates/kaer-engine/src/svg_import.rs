//! `draw` SVG import: markup → one editable group of kaer nodes.
//!
//! usvg does the SVG work (CSS, `<use>`, units, viewBox, markers, shapes →
//! paths); this module maps its tree onto the scene model:
//!
//! - groups keep their SVG ids (as readable kaer ids and as names), opacity and
//!   blend mode. Anonymous groups dissolve: usvg makes one for each element with a
//!   transform, opacity or blend mode, so transforms are baked and opacity/blend
//!   move onto the single element inside (kaer node opacity is group opacity);
//!   one stays only to hold several children, a clip, or a child with its own
//!   blend mode (which the group's opacity or blend isolates);
//! - transforms are baked into path data, so shapes sit at 0,0 in the SVG's px
//!   (its viewBox mapped to width/height) inside the import group, which carries
//!   `x`, `y` and `scale`;
//! - fills and strokes keep colour + opacity, linear/radial gradients
//!   (`"units": "user"`), widths, caps, joins and dashes; clip paths become mask
//!   groups; masks, filters and patterns are reported and skipped;
//! - `<text>` becomes kaer text nodes: a pre-pass swaps each text element for a
//!   placeholder group so usvg still resolves its transform, paint and `<use>`
//!   copies. Text kaer cannot express (text on a path, per-glyph positions,
//!   mixed styles…) is outlined with [`ImportOptions::fontdb`] when given, else
//!   approximated with a warning;
//! - embedded raster images become image nodes plus an [`ImportedImage`] each,
//!   for the engine to store as assets ([`set_asset`]). External hrefs are never
//!   read: no file or network access happens here.

use crate::pathdata::PathData;
use kaer_core::color::Rgba;
use kaer_core::error::{KaerError, Result};
use kaer_core::geom::Affine;
use kaer_core::ids;
use kaer_core::props;
use resvg::usvg;
use resvg::usvg::roxmltree;
use resvg::usvg::tiny_skia_path::PathSegment;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

/// Baseline of a text node's first line below its origin, in em (kaer text
/// nodes put local (0,0) at the top of the first line; matches kaer-render).
pub const TEXT_ASCENT: f64 = 0.8;

/// Largest SVG accepted, in bytes.
pub const MAX_SVG_BYTES: usize = 32 * 1024 * 1024;

/// Most nodes one import creates (the rest is skipped with a warning).
pub const MAX_NODES: usize = 20_000;

const MAX_XML_DEPTH: usize = 256;
const MAX_TREE_DEPTH: usize = 64;
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// Geometry of both placeholder paths (never emitted).
const PLACEHOLDER_D: &str = "M0 0h0.01v0.01h-0.01z";
/// The paint carrier takes the text's fill and stroke, whatever CSS says about paths.
const CARRIER_STYLE: &str = "fill:inherit;fill-opacity:inherit;fill-rule:inherit;stroke:inherit;stroke-opacity:inherit;\
stroke-width:inherit;stroke-linecap:inherit;stroke-linejoin:inherit;stroke-miterlimit:inherit;stroke-dasharray:inherit;\
stroke-dashoffset:inherit;visibility:inherit;display:inline;opacity:1;marker-start:none;marker-mid:none;marker-end:none;\
filter:none;clip-path:none;mask:none";
/// The marker path is found by its gradient's id, which survives `<use>` copies.
const MARKER_STYLE: &str = "fill-opacity:1;stroke:none;visibility:visible;display:inline;opacity:1;marker-start:none;\
marker-mid:none;marker-end:none;filter:none;clip-path:none;mask:none";

/// How to place and name an import.
#[derive(Clone, Debug)]
pub struct ImportOptions {
    /// Name of the import group (default: the root `<svg>`'s id, else "svg").
    pub name: Option<String>,
    /// Where the SVG's (0,0) lands, px.
    pub x: f64,
    /// Where the SVG's (0,0) lands, px.
    pub y: f64,
    /// Scale factor for the whole import (default 1).
    pub scale: f64,
    /// Ids already used in the target scene. Every imported node gets an
    /// explicit, readable id that avoids these (`sky` → `sky-2`).
    pub reserved_ids: Vec<String>,
    /// Fonts for outlining text that cannot become a text node (and for
    /// `text_as_paths`). `None`: such text is approximated as text nodes.
    pub fontdb: Option<Arc<usvg::fontdb::Database>>,
    /// Outline all text as paths (needs `fontdb` with fonts).
    pub text_as_paths: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions { name: None, x: 0.0, y: 0.0, scale: 1.0, reserved_ids: Vec::new(), fontdb: None, text_as_paths: false }
    }
}

/// A raster image found in the SVG. Its image node carries `"asset": ""` until
/// the engine stores `data` and calls [`set_asset`] with the asset hash.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedImage {
    /// Id of the image node inside [`SvgImport::node`].
    pub node_id: String,
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
    pub mime: String,
    /// The encoded image bytes as embedded in the SVG.
    pub data: Vec<u8>,
}

/// Result of [`import_svg`].
#[derive(Clone, Debug, PartialEq)]
pub struct SvgImport {
    /// One group node (nested `children`, explicit ids) for `EditOp::Create`.
    pub node: Value,
    /// Embedded raster images to store as assets.
    pub images: Vec<ImportedImage>,
    /// Non-fatal notes: skipped filters/masks, approximated text…
    pub warnings: Vec<String>,
    /// The SVG's size in px (width, height).
    pub size: [f64; 2],
    /// Nodes in `node`, the group included.
    pub nodes: usize,
}

/// Set the `asset` of the image node `node_id` anywhere inside `node`.
/// Returns false when there is no such image node.
pub fn set_asset(node: &mut Value, node_id: &str, asset: &str) -> bool {
    let Some(obj) = node.as_object_mut() else { return false };
    if obj.get("id").and_then(Value::as_str) == Some(node_id) && obj.get("type").and_then(Value::as_str) == Some("image") {
        obj.insert("asset".into(), json!(asset));
        return true;
    }
    match obj.get_mut("children") {
        Some(Value::Array(kids)) => kids.iter_mut().any(|k| set_asset(k, node_id, asset)),
        _ => false,
    }
}

/// Convert SVG markup into one group node. Errors (`invalid_argument`, at
/// `svg`) carry a hint; junk input never panics.
///
/// Common near-SVG input is repaired first: a fragment without an `<svg>` root
/// (`<path …/>`), an `<svg>` inside chatter, Markdown fences or an XHTML page,
/// an undeclared `xlink:` prefix, and HTML entities like `&nbsp;`.
pub fn import_svg(svg: &str, opts: &ImportOptions) -> Result<SvgImport> {
    if svg.len() > MAX_SVG_BYTES {
        return Err(KaerError::invalid(format!("the SVG is too large ({} MB; max {} MB)", svg.len() / 1_048_576, MAX_SVG_BYTES / 1_048_576))
            .with_hint("simplify it or import it in parts")
            .at("svg"));
    }
    if svg.trim().is_empty() {
        return Err(KaerError::invalid("the SVG is empty").with_hint("pass markup like <svg viewBox='0 0 100 100'>…</svg>").at("svg"));
    }
    if !opts.scale.is_finite() || opts.scale == 0.0 || !opts.x.is_finite() || !opts.y.is_finite() {
        return Err(KaerError::invalid("x, y and scale must be finite numbers (scale ≠ 0)").at("scale"));
    }
    let src = fix_source(svg)?;
    let prepared = prepare(&src, opts)?;
    let (tree, prepared) = match build_tree(&prepared.source, opts) {
        Ok(tree) => (tree, prepared),
        Err(e) if !prepared.texts.is_empty() => {
            // the placeholders should never break a document; if they do, let usvg have the text
            let mut plain = Prepared::plain(src.clone());
            plain.usvg_texts = prepared.usvg_texts + prepared.texts.len();
            plain.root_id = prepared.root_id;
            plain.warnings = prepared.warnings;
            match build_tree(&src, opts) {
                Ok(tree) => (tree, plain),
                Err(_) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    };
    let size = tree.size();
    let mut conv = Conv {
        prefix: prepared.prefix.clone(),
        texts: prepared.texts.clone(),
        used: opts.reserved_ids.iter().cloned().collect(),
        warnings: prepared.warnings.clone(),
        images: Vec::new(),
        count: 0,
        truncated: false,
        outlined: 0,
    };
    let name = opts.name.clone().filter(|n| !n.trim().is_empty()).or_else(|| prepared.root_id.clone()).unwrap_or_else(|| "svg".into());
    let root_id = conv.claim(&name);
    let root = tree.root();
    let children = conv.children(root, affine(root.transform()), 0);
    if children.is_empty() {
        return Err(KaerError::invalid("the SVG has nothing visible to import")
            .with_hint("shapes need a fill or stroke; check display/visibility, and that the content is not only inside <defs>")
            .at("svg"));
    }
    if conv.outlined < prepared.usvg_texts {
        let missing = prepared.usvg_texts - conv.outlined;
        conv.warn(format!("{missing} text element(s) could not be outlined (no fonts given or none matched) and were skipped"));
    }
    let mut group = Map::new();
    group.insert("id".into(), json!(root_id));
    group.insert("type".into(), json!("group"));
    group.insert("name".into(), json!(name));
    group.insert("x".into(), num(opts.x));
    group.insert("y".into(), num(opts.y));
    if (opts.scale - 1.0).abs() > 1e-12 {
        group.insert("scale".into(), num(opts.scale));
    }
    group.insert("children".into(), Value::Array(children));
    Ok(SvgImport {
        node: Value::Object(group),
        images: conv.images,
        warnings: conv.warnings,
        size: [size.width() as f64, size.height() as f64],
        nodes: conv.count + 1,
    })
}

/// usvg settings for an import: embedded images only, and the given fonts
/// with the renderer's default family, so text without a `font-family` is
/// outlined in the family a text node draws in (usvg's own default is Times).
fn usvg_options(opts: &ImportOptions) -> usvg::Options<'static> {
    let base = usvg::Options::default();
    let fontdb = opts.fontdb.clone().unwrap_or_else(|| base.fontdb.clone());
    usvg::Options {
        // embedded data: URLs only; never touch the file system or network
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_: &str, _: &usvg::Options| -> Option<usvg::ImageKind> { None }),
        },
        // kaer_render points the generic sans-serif at its default family.
        font_family: fontdb.family_name(&usvg::fontdb::Family::SansSerif).to_string(),
        fontdb,
        ..base
    }
}

fn build_tree(source: &str, opts: &ImportOptions) -> Result<usvg::Tree> {
    let doc = parse_doc(source).map_err(|e| invalid_svg(&e.to_string()))?;
    let opt = usvg_options(opts);
    // usvg is robust, but a converter bug must not take the engine down
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| usvg::Tree::from_xmltree(&doc, &opt))) {
        Ok(Ok(tree)) => Ok(tree),
        Ok(Err(usvg::Error::InvalidSize)) => Err(KaerError::invalid("the SVG has no usable size")
            .with_hint("give the <svg> a positive width and height, or a viewBox like viewBox='0 0 400 300'")
            .at("svg")),
        Ok(Err(usvg::Error::ElementsLimitReached)) => {
            Err(KaerError::invalid("the SVG has too many elements").with_hint("simplify it or import it in parts").at("svg"))
        }
        Ok(Err(e)) => Err(invalid_svg(&e.to_string())),
        Err(_) => Err(KaerError::invalid("the SVG could not be converted")
            .with_hint("simplify it (filters, nested <use>, unusual fonts) and try again")
            .at("svg")),
    }
}

fn invalid_svg(msg: &str) -> KaerError {
    KaerError::invalid(format!("could not read the SVG: {msg}"))
        .with_hint("pass one well-formed <svg>…</svg> document (attributes quoted, tags closed)")
        .at("svg")
}

fn parse_doc(s: &str) -> std::result::Result<roxmltree::Document<'_>, roxmltree::Error> {
    roxmltree::Document::parse_with_options(s, roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 4_000_000 })
}

/// Byte index of the first `<svg` start tag.
fn svg_tag_start(s: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = s[from..].find("<svg") {
        let at = from + i;
        match s[at + 4..].chars().next() {
            Some(c) if c.is_whitespace() || c == '>' || c == '/' => return Some(at),
            Some(_) => from = at + 4,
            None => return None,
        }
    }
    None
}

/// Common HTML entities (as code points) that XML does not predefine.
fn html_entity(name: &str) -> Option<u32> {
    Some(match name {
        "nbsp" => 160,
        "copy" => 169,
        "reg" => 174,
        "trade" => 8482,
        "hellip" => 8230,
        "mdash" => 8212,
        "ndash" => 8211,
        "lsquo" => 8216,
        "rsquo" => 8217,
        "ldquo" => 8220,
        "rdquo" => 8221,
        "laquo" => 171,
        "raquo" => 187,
        "bull" => 8226,
        "middot" => 183,
        "deg" => 176,
        "times" => 215,
        "euro" => 8364,
        "shy" => 173,
        "ensp" => 8194,
        "emsp" => 8195,
        "thinsp" => 8201,
        _ => return None,
    })
}

/// Drop a leading XML declaration and simple DOCTYPE (before wrapping a fragment).
fn strip_prolog(s: &str) -> &str {
    let mut s = s.trim_start();
    if s.starts_with("<?xml") {
        s = s.split_once("?>").map(|(_, rest)| rest.trim_start()).unwrap_or("");
    }
    if s.starts_with("<!DOCTYPE") {
        if let Some((head, rest)) = s.split_once('>') {
            if !head.contains('[') {
                s = rest.trim_start();
            }
        }
    }
    s
}

/// Make common near-SVG input parse: a fragment without an `<svg>` root, an
/// `<svg>` embedded in other text or XHTML, undeclared prefixes and HTML entities.
fn fix_source(svg: &str) -> Result<String> {
    enum Step {
        Done,
        /// An `<svg>` root without a namespace, starting at this byte.
        DefaultNs(usize),
        Extract(Range<usize>),
        Declare(String),
        Entity(String),
        Fail(String),
    }
    let mut src = svg.trim_start_matches('\u{feff}').trim().to_string();
    let (mut wrapped, mut extracted) = (false, false);
    let mut declared: Vec<String> = Vec::new();
    for _ in 0..24 {
        let step = match parse_doc(&src) {
            Ok(doc) => {
                let root = doc.root_element();
                let is_svg = root.tag_name().name() == "svg";
                if is_svg && root.tag_name().namespace() == Some(SVG_NS) {
                    Step::Done
                } else if is_svg && root.tag_name().namespace().is_none() {
                    Step::DefaultNs(root.range().start)
                } else {
                    match doc.descendants().skip(1).find(|n| is_el(n, "svg")) {
                        Some(inner) if !extracted => Step::Extract(inner.range()),
                        _ => Step::Fail(format!("the root element is <{}>, not <svg>", root.tag_name().name())),
                    }
                }
            }
            Err(roxmltree::Error::UnknownNamespace(prefix, _)) => Step::Declare(prefix),
            Err(roxmltree::Error::UnknownEntityReference(name, _)) => Step::Entity(name),
            Err(e) => Step::Fail(e.to_string()),
        };
        match step {
            Step::Done => return Ok(src),
            Step::DefaultNs(at) => {
                // usvg reads un-namespaced SVG, but its <use> recursion checks need the namespace
                let tag_end = src[at..].find('>').map_or(src.len(), |e| at + e);
                if !src[at..].starts_with("<svg") || src[at..tag_end].contains("xmlns=") {
                    return Ok(src);
                }
                src.insert_str(at + 4, &format!(" xmlns=\"{SVG_NS}\""));
            }
            Step::Extract(range) => {
                extracted = true;
                src = src[range].to_string();
            }
            Step::Declare(prefix) => {
                let at = svg_tag_start(&src).filter(|_| !declared.contains(&prefix));
                let Some(at) = at else {
                    return Err(invalid_svg(&format!("the namespace prefix \"{prefix}\" is not declared")));
                };
                let uri = if prefix == "xlink" { XLINK_NS.to_string() } else { format!("urn:x-undeclared:{prefix}") };
                src.insert_str(at + 4, &format!(" xmlns:{prefix}=\"{uri}\""));
                declared.push(prefix);
            }
            Step::Entity(name) => match html_entity(&name) {
                Some(code) => src = src.replace(&format!("&{name};"), &format!("&#{code};")),
                None => return Err(invalid_svg(&format!("unknown entity &{name};"))),
            },
            Step::Fail(msg) => {
                // an <svg>…</svg> inside other text (chatter, Markdown fences)
                if !extracted {
                    if let (Some(i), Some(j)) = (svg_tag_start(&src), src.rfind("</svg>")) {
                        if i < j && (i > 0 || j + 6 < src.len()) {
                            extracted = true;
                            src = src[i..j + 6].to_string();
                            continue;
                        }
                    }
                }
                // a fragment: wrap it
                if !wrapped && svg_tag_start(&src).is_none() {
                    wrapped = true;
                    src = format!("<svg xmlns=\"{SVG_NS}\" xmlns:xlink=\"{XLINK_NS}\">{}</svg>", strip_prolog(&src));
                    continue;
                }
                return Err(invalid_svg(&msg));
            }
        }
    }
    Err(invalid_svg("the markup could not be repaired"))
}

// ───────────────────────────── pre-pass ─────────────────────────────

/// A `<text>` element turned into a text node.
#[derive(Clone, Debug, PartialEq)]
struct TextInfo {
    /// Lines joined with `\n`.
    content: String,
    /// Anchor x in the text's own coordinates.
    x: f64,
    /// First baseline y in the text's own coordinates.
    baseline: f64,
    size: f64,
    family: Option<String>,
    weight: u32,
    italic: bool,
    /// start | middle | end
    align: &'static str,
    line_height: f64,
    letter_spacing: f64,
    /// The element's SVG id ("" when none).
    id: String,
}

struct Prepared {
    /// The SVG with text elements swapped for placeholders.
    source: String,
    texts: Vec<TextInfo>,
    /// Marker gradient ids are `{prefix}{index}`.
    prefix: String,
    /// Text elements left for usvg to outline.
    usvg_texts: usize,
    /// The root `<svg>` element's id, if any.
    root_id: Option<String>,
    warnings: Vec<String>,
}

impl Prepared {
    fn plain(source: String) -> Self {
        Prepared { source, texts: Vec::new(), prefix: "\u{0}".into(), usvg_texts: 0, root_id: None, warnings: Vec::new() }
    }
}

fn is_el(n: &roxmltree::Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && matches!(n.tag_name().namespace(), None | Some(SVG_NS))
}

fn href<'a>(n: &roxmltree::Node<'a, '_>) -> Option<&'a str> {
    n.attribute((XLINK_NS, "href")).or_else(|| n.attribute("href"))
}

fn push_unique(list: &mut Vec<String>, msg: String) {
    if !list.contains(&msg) {
        list.push(msg);
    }
}

fn add_reason(list: &mut Vec<&'static str>, reason: &'static str) {
    if !list.contains(&reason) {
        list.push(reason);
    }
}

/// The root viewport size in user units (for percentages in text positions).
fn viewport(root: &roxmltree::Node) -> (f64, f64) {
    if let Some(vb) = root.attribute("viewBox") {
        let n: Vec<f64> = vb.split(|c: char| c.is_whitespace() || c == ',').filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
        if let [_, _, w, h] = n[..] {
            if w > 0.0 && h > 0.0 {
                return (w, h);
            }
        }
    }
    let side = |name: &str| root.attribute(name).and_then(|v| parse_length(v, 16.0, 100.0)).filter(|v| *v > 0.0).unwrap_or(100.0);
    (side("width"), side("height"))
}

fn prepare(src: &str, opts: &ImportOptions) -> Result<Prepared> {
    let doc = parse_doc(src).map_err(|e| invalid_svg(&e.to_string()))?;
    // nesting depth per node (document order visits parents first); usvg recurses
    // over the tree, so very deep markup is refused up front
    let slots = doc.descendants().map(|n| n.id().get_usize()).max().map_or(0, |m| m + 1);
    let mut depth = vec![0usize; slots];
    for n in doc.descendants() {
        let d = n.parent().and_then(|p| depth.get(p.id().get_usize()).copied()).map_or(0, |pd| pd + 1);
        if d > MAX_XML_DEPTH {
            return Err(KaerError::invalid(format!("the SVG nests elements more than {MAX_XML_DEPTH} deep"))
                .with_hint("flatten its groups")
                .at("svg"));
        }
        if let Some(slot) = depth.get_mut(n.id().get_usize()) {
            *slot = d;
        }
    }
    let fonts = opts.fontdb.as_ref().is_some_and(|db| !db.is_empty());
    let mut warnings = Vec::new();
    if opts.text_as_paths && !fonts {
        warnings.push("text_as_paths needs fonts; text was imported as text nodes".to_string());
    }
    let css = Css::from_doc(&doc);
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        if is_el(&n, "image") {
            if let Some(h) = href(&n) {
                if !h.trim_start().starts_with("data:") {
                    push_unique(
                        &mut warnings,
                        format!("external image \"{}\" was not imported; embed it as a data: URL or import the file with library", cut(h, 60)),
                    );
                }
            }
        }
        if is_el(&n, "foreignObject") {
            push_unique(&mut warnings, "foreignObject (HTML) content is not imported".into());
        }
    }
    let mut prefix = "kaer-text-".to_string();
    let mut k = 1;
    while src.contains(&prefix) {
        k += 1;
        prefix = format!("kaer-text{k}-");
    }
    let (vw, vh) = viewport(&doc.root_element());
    let mut texts = Vec::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut usvg_texts = 0;
    for el in doc.descendants().filter(|n| is_el(n, "text")) {
        if el.ancestors().skip(1).any(|a| is_el(&a, "text")) {
            continue;
        }
        // mask and pattern content is not imported at all
        if el.ancestors().skip(1).any(|a| is_el(&a, "mask") || is_el(&a, "pattern")) {
            continue;
        }
        // clip paths cannot hold groups: leave their text to usvg
        if el.ancestors().skip(1).any(|a| is_el(&a, "clipPath")) || (opts.text_as_paths && fonts) {
            usvg_texts += 1;
            continue;
        }
        let Some((info, reasons)) = text_info(&el, &css, (vw, vh), &mut warnings) else { continue };
        if !reasons.is_empty() {
            if fonts {
                usvg_texts += 1;
                continue;
            }
            push_unique(
                &mut warnings,
                format!("text \"{}\" uses {}; imported as plain text (outlining it needs fonts)", cut(&info.content, 40), reasons.join(", ")),
            );
        }
        let effects = ["clip-path", "mask", "filter"].iter().any(|p| style_value(&el, p, &css).is_some_and(|v| v != "none"));
        if effects {
            push_unique(&mut warnings, format!("text \"{}\": clip paths, masks and filters on text are not imported", cut(&info.content, 40)));
        }
        let marker = format!("{prefix}{}", texts.len());
        edits.push((el.range(), placeholder(src, &el, &css, &marker)));
        texts.push(info);
    }
    let root_id = doc.root_element().attribute("id").map(str::to_string).filter(|s| !s.trim().is_empty());
    let mut source = src.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (range, rep) in edits {
        if range.end <= source.len() && source.is_char_boundary(range.start) && source.is_char_boundary(range.end) {
            source.replace_range(range, &rep);
        }
    }
    Ok(Prepared { source, texts, prefix, usvg_texts, root_id, warnings })
}

/// `<g …the text's paint/transform attributes…>` holding a paint-carrier path
/// (inherits the text's fill and stroke) and a marker path whose fill is the
/// gradient `marker`, so the converter can find it even inside `<use>` copies.
fn placeholder(src: &str, el: &roxmltree::Node, css: &Css, marker: &str) -> String {
    let mut s = String::from("<g");
    for a in el.attributes() {
        let skip = a.namespace().is_none()
            && matches!(a.name(), "x" | "y" | "dx" | "dy" | "rotate" | "textLength" | "lengthAdjust" | "id" | "clip-path" | "mask" | "filter" | "style");
        let r = a.range();
        if skip || r.end > src.len() || !src.is_char_boundary(r.start) || !src.is_char_boundary(r.end) {
            continue;
        }
        s.push(' ');
        s.push_str(&src[r]);
    }
    // stylesheet rules that matched the <text> (e.g. `text { fill: … }`) may not
    // match the placeholder: inline them, with the element's own style last
    let mut style = String::new();
    let own = el.attribute("style").map(parse_decls).unwrap_or_default();
    for (k, v) in css.declarations(el).into_iter().chain(own) {
        if !matches!(k.as_str(), "clip-path" | "mask" | "filter") {
            style.push_str(&k);
            style.push(':');
            style.push_str(&v);
            style.push(';');
        }
    }
    if !style.is_empty() {
        s.push_str(" style=\"");
        s.push_str(&style.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;"));
        s.push('"');
    }
    s.push_str(&format!(
        "><linearGradient id=\"{marker}\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\">\
<stop offset=\"0\" stop-color=\"#000\"/><stop offset=\"1\" stop-color=\"#fff\"/></linearGradient>\
<path d=\"{PLACEHOLDER_D}\" style=\"{CARRIER_STYLE}\"/>\
<path d=\"{PLACEHOLDER_D}\" style=\"fill:url(#{marker});{MARKER_STYLE}\"/></g>"
    ));
    s
}

/// One line of a text element being read.
struct Line {
    text: String,
    x: f64,
    y: f64,
}

/// Read a `<text>` element: content, position and font. Returns the reasons it
/// cannot be represented exactly (empty when it can), or `None` for empty text.
/// `view` is the viewport size, for percentage positions.
fn text_info(el: &roxmltree::Node, css: &Css, view: (f64, f64), warnings: &mut Vec<String>) -> Option<(TextInfo, Vec<&'static str>)> {
    let mut reasons: Vec<&'static str> = Vec::new();
    let size = font_size(el, css);
    let (vw, vh) = view;
    let preserve = el.ancestors().find_map(|a| a.attribute((XML_NS, "space"))) == Some("preserve");
    let (x0, many_x) = coords(el.attribute("x"), size, vw);
    let (y0, many_y) = coords(el.attribute("y"), size, vh);
    let (dx0, many_dx) = coords(el.attribute("dx"), size, vw);
    let (dy0, many_dy) = coords(el.attribute("dy"), size, vh);
    if many_x || many_y || many_dx || many_dy {
        add_reason(&mut reasons, "per-glyph positions");
    }
    if el.has_attribute("rotate") {
        add_reason(&mut reasons, "rotated glyphs");
    }
    if el.has_attribute("textLength") {
        add_reason(&mut reasons, "stretched text (textLength)");
    }
    if inherited(el, "writing-mode", css).is_some_and(|wm| wm.starts_with("tb") || wm.starts_with("vertical")) {
        add_reason(&mut reasons, "vertical text");
    }
    if inherited(el, "text-decoration", css).is_some_and(|d| ["underline", "overline", "line-through"].iter().any(|k| d.contains(k))) {
        add_reason(&mut reasons, "text decoration");
    }
    let base_style = style_signature(el, css);
    let mut lines = vec![Line { text: String::new(), x: x0.unwrap_or(0.0) + dx0.unwrap_or(0.0), y: y0.unwrap_or(0.0) + dy0.unwrap_or(0.0) }];
    for child in el.children() {
        if child.is_text() {
            if let Some(l) = lines.last_mut() {
                l.text.push_str(child.text().unwrap_or_default());
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        let tag = child.tag_name().name();
        if matches!(tag, "title" | "desc" | "metadata") {
            continue;
        }
        if tag == "textPath" {
            add_reason(&mut reasons, "text on a path");
        }
        if tag == "tspan" {
            let (ty, m1) = coords(child.attribute("y"), size, vh);
            let (tdy, m2) = coords(child.attribute("dy"), size, vh);
            let (tx, m3) = coords(child.attribute("x"), size, vw);
            let (tdx, m4) = coords(child.attribute("dx"), size, vw);
            if m1 || m2 || m3 || m4 {
                add_reason(&mut reasons, "per-glyph positions");
            }
            if child.has_attribute("rotate") {
                add_reason(&mut reasons, "rotated glyphs");
            }
            let new_line = ty.is_some() || (tx.is_some() && tdy.is_some_and(|d| d != 0.0));
            let Some(last) = lines.last_mut() else { continue };
            let empty = last.text.trim().is_empty();
            if new_line {
                let y = ty.unwrap_or(last.y) + tdy.unwrap_or(0.0);
                let x = tx.unwrap_or(last.x) + tdx.unwrap_or(0.0);
                if empty {
                    last.x = x;
                    last.y = y;
                } else {
                    lines.push(Line { text: String::new(), x, y });
                }
            } else {
                if tdy.is_some_and(|d| d.abs() > 1e-9) {
                    add_reason(&mut reasons, "shifted baselines");
                }
                match (tx, tdx) {
                    (Some(tx), dx) if empty => last.x = tx + dx.unwrap_or(0.0),
                    (None, Some(dx)) if empty => last.x += dx,
                    (Some(_), _) => add_reason(&mut reasons, "per-glyph positions"),
                    (None, Some(dx)) if dx.abs() > 1e-9 => add_reason(&mut reasons, "per-glyph positions"),
                    _ => {}
                }
            }
            let mut nested = child.descendants().skip(1).filter(roxmltree::Node::is_element);
            if nested.any(|d| ["x", "y", "dx", "dy", "rotate"].iter().any(|a| d.has_attribute(*a))) {
                add_reason(&mut reasons, "per-glyph positions");
            }
        }
        for d in child.descendants().filter(roxmltree::Node::is_element) {
            if style_signature(&d, css) != base_style {
                add_reason(&mut reasons, "mixed styles");
            }
            if style_value(&d, "baseline-shift", css).is_some_and(|v| !matches!(v.as_str(), "0" | "baseline" | "inherit")) {
                add_reason(&mut reasons, "shifted baselines");
            }
        }
        let t: String = child
            .descendants()
            .filter(|d| d.is_text() && !d.ancestors().any(|a| is_el(&a, "title") || is_el(&a, "desc")))
            .filter_map(|d| d.text())
            .collect();
        if let Some(l) = lines.last_mut() {
            l.text.push_str(&t);
        }
    }
    let lines: Vec<Line> =
        lines.into_iter().map(|l| Line { text: clean_space(&l.text, preserve), ..l }).filter(|l| !l.text.trim().is_empty()).collect();
    let first = lines.first()?;
    let content: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let mut line_height = 1.2;
    if lines.len() > 1 {
        let step = (lines[lines.len() - 1].y - first.y) / (lines.len() - 1) as f64;
        if lines.windows(2).any(|w| ((w[1].y - w[0].y) - step).abs() > 0.5) {
            push_unique(warnings, format!("text \"{}\": uneven line spacing was evened out", cut(&content, 40)));
        }
        if step > 0.0 {
            line_height = (step / size * 1000.0).round() / 1000.0;
        } else {
            push_unique(warnings, format!("text \"{}\": lines out of order were stacked downwards", cut(&content, 40)));
        }
        if lines.iter().any(|l| (l.x - first.x).abs() > 0.5) {
            push_unique(warnings, format!("text \"{}\": lines starting at different x were aligned", cut(&content, 40)));
        }
    }
    let align = match inherited(el, "text-anchor", css).as_deref() {
        Some("middle") => "middle",
        Some("end") => "end",
        _ => "start",
    };
    let shift = match style_value(el, "dominant-baseline", css).or_else(|| style_value(el, "alignment-baseline", css)).as_deref() {
        Some("middle" | "central") => 0.35,
        Some("hanging" | "text-before-edge" | "text-top") => TEXT_ASCENT,
        Some("text-after-edge" | "text-bottom" | "ideographic") => -0.2,
        _ => 0.0,
    };
    let weight = match inherited(el, "font-weight", css).as_deref() {
        Some("bold" | "bolder") => 700,
        Some("lighter") => 300,
        Some(w) => w.trim().parse::<f64>().ok().filter(|w| w.is_finite()).map_or(400, |w| (w.clamp(100.0, 900.0) / 100.0).round() as u32 * 100),
        None => 400,
    };
    let italic = inherited(el, "font-style", css).is_some_and(|s| s.starts_with("italic") || s.starts_with("oblique"));
    let letter_spacing = match inherited(el, "letter-spacing", css) {
        Some(v) if v != "normal" => parse_length(&v, size, size).unwrap_or(0.0),
        _ => 0.0,
    };
    let family = inherited(el, "font-family", css).map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    let info = TextInfo {
        baseline: first.y + shift * size,
        x: first.x,
        content,
        size,
        family,
        weight,
        italic,
        align,
        line_height,
        letter_spacing,
        id: el.attribute("id").unwrap_or_default().to_string(),
    };
    Some((info, reasons))
}

/// Newlines and tabs become spaces; unless `preserve`, runs of spaces collapse
/// and the ends are trimmed.
fn clean_space(s: &str, preserve: bool) -> String {
    let spaced: String = s.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect();
    if preserve {
        return spaced;
    }
    spaced.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// First value of a coordinate list (`em` for em units, `percent_of` for %),
/// and whether there were several.
fn coords(attr: Option<&str>, em: f64, percent_of: f64) -> (Option<f64>, bool) {
    let Some(a) = attr else { return (None, false) };
    let mut parts = a.split(|c: char| c.is_whitespace() || c == ',').filter(|p| !p.is_empty());
    let first = parts.next().and_then(|p| parse_length(p, em, percent_of));
    (first, parts.next().is_some())
}

/// A CSS/SVG length in px; `em` for em/ex, `percent_of` for %.
fn parse_length(s: &str, em: f64, percent_of: f64) -> Option<f64> {
    const UNITS: [(&str, f64); 8] =
        [("px", 1.0), ("pt", 4.0 / 3.0), ("pc", 16.0), ("mm", 96.0 / 25.4), ("cm", 96.0 / 2.54), ("in", 96.0), ("rem", 16.0), ("Q", 96.0 / 101.6)];
    let s = s.trim();
    let (numtext, factor) = if let Some(n) = s.strip_suffix('%') {
        (n, percent_of / 100.0)
    } else if let Some((n, f)) = UNITS.iter().find_map(|(u, f)| s.strip_suffix(u).map(|n| (n, *f))) {
        (n, f)
    } else if let Some(n) = s.strip_suffix("em") {
        (n, em)
    } else if let Some(n) = s.strip_suffix("ex") {
        (n, em * 0.5)
    } else {
        (s, 1.0)
    };
    numtext.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * factor)
}

/// Computed font size: walk from the root down, resolving relative sizes.
fn font_size(el: &roxmltree::Node, css: &Css) -> f64 {
    let chain: Vec<roxmltree::Node> = el.ancestors().filter(roxmltree::Node::is_element).collect();
    let mut size = 16.0;
    for n in chain.iter().rev() {
        if let Some(v) = style_value(n, "font-size", css) {
            let next = match v.as_str() {
                "xx-small" => Some(9.0),
                "x-small" => Some(10.0),
                "small" => Some(13.0),
                "medium" => Some(16.0),
                "large" => Some(18.0),
                "x-large" => Some(24.0),
                "xx-large" => Some(32.0),
                "larger" => Some(size * 1.2),
                "smaller" => Some(size / 1.2),
                other => parse_length(other, size, size),
            };
            if let Some(s) = next.filter(|s| *s > 0.0 && s.is_finite()) {
                size = s;
            }
        }
    }
    size
}

/// The element's own value for a property: inline style, then stylesheet rules,
/// then the presentation attribute.
fn style_value(n: &roxmltree::Node, name: &str, css: &Css) -> Option<String> {
    if let Some(style) = n.attribute("style") {
        if let Some((_, v)) = parse_decls(style).into_iter().rev().find(|(k, _)| k == name) {
            return Some(v);
        }
    }
    if let Some(v) = css.value(n, name) {
        return Some(v);
    }
    n.attribute(name).map(|s| s.trim().to_string())
}

/// Inherited value: the nearest element (self first) that sets it.
fn inherited(n: &roxmltree::Node, name: &str, css: &Css) -> Option<String> {
    n.ancestors().filter(roxmltree::Node::is_element).find_map(|a| style_value(&a, name, css).filter(|v| v != "inherit"))
}

/// What makes runs of text look different (for "mixed styles").
fn style_signature(n: &roxmltree::Node, css: &Css) -> Vec<Option<String>> {
    let mut sig: Vec<Option<String>> =
        ["fill", "stroke", "font-weight", "font-family", "font-style", "text-decoration"].iter().map(|p| inherited(n, p, css)).collect();
    sig.push(Some(format!("{:.2}", font_size(n, css))));
    sig
}

fn parse_decls(body: &str) -> Decls {
    body.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().trim_end_matches("!important").trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

/// A tiny stylesheet reader: rules with simple selectors (`text`, `.cls`,
/// `#id`, `tspan.cls`, `*`) from every `<style>` element. Enough to pick up
/// font settings exported by design tools; other selectors are ignored.
/// CSS declarations as (property, value), in source order.
type Decls = Vec<(String, String)>;

#[derive(Default)]
struct Css {
    rules: Vec<(Selector, Decls)>,
}

struct Selector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

impl Selector {
    fn parse(s: &str) -> Option<Selector> {
        let s = s.trim();
        if s.is_empty() || s.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~' | ':' | '[' | '(')) {
            return None;
        }
        let mut sel = Selector { tag: None, id: None, classes: Vec::new() };
        let head_len = s.find(['.', '#']).unwrap_or(s.len());
        let head = &s[..head_len];
        if !head.is_empty() && head != "*" {
            sel.tag = Some(head.to_string());
        }
        let mut rest = &s[head_len..];
        while let Some(kind) = rest.chars().next() {
            let body = &rest[kind.len_utf8()..];
            let len = body.find(['.', '#']).unwrap_or(body.len());
            let name = &body[..len];
            if name.is_empty() {
                return None;
            }
            if kind == '.' {
                sel.classes.push(name.to_string());
            } else {
                sel.id = Some(name.to_string());
            }
            rest = &body[len..];
        }
        Some(sel)
    }

    fn specificity(&self) -> usize {
        100 * usize::from(self.id.is_some()) + 10 * self.classes.len() + usize::from(self.tag.is_some())
    }

    fn matches(&self, n: &roxmltree::Node) -> bool {
        if self.tag.as_deref().is_some_and(|t| n.tag_name().name() != t) {
            return false;
        }
        if self.id.as_deref().is_some_and(|id| n.attribute("id") != Some(id)) {
            return false;
        }
        let classes: Vec<&str> = n.attribute("class").map(|c| c.split_whitespace().collect()).unwrap_or_default();
        self.classes.iter().all(|c| classes.contains(&c.as_str()))
    }
}

impl Css {
    fn from_doc(doc: &roxmltree::Document) -> Css {
        let mut css = Css::default();
        for style in doc.descendants().filter(|n| is_el(n, "style")) {
            let text: String = style.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect();
            let text = strip_comments(&text);
            for block in text.split('}') {
                let Some((selectors, body)) = block.split_once('{') else { continue };
                let selectors = selectors.trim();
                if selectors.starts_with('@') {
                    continue;
                }
                let decls = parse_decls(body);
                if decls.is_empty() {
                    continue;
                }
                for s in selectors.split(',') {
                    if let Some(sel) = Selector::parse(s) {
                        css.rules.push((sel, decls.clone()));
                    }
                }
            }
        }
        css
    }

    /// Every matching declaration, lowest priority first (specificity, then order).
    fn declarations(&self, n: &roxmltree::Node) -> Decls {
        let mut hits: Vec<(usize, usize, &Decls)> =
            self.rules.iter().enumerate().filter(|(_, (s, _))| s.matches(n)).map(|(i, (s, d))| (s.specificity(), i, d)).collect();
        hits.sort_by_key(|h| (h.0, h.1));
        hits.into_iter().flat_map(|(_, _, d)| d.iter().cloned()).collect()
    }

    fn value(&self, n: &roxmltree::Node, name: &str) -> Option<String> {
        if self.rules.is_empty() {
            return None;
        }
        self.declarations(n).into_iter().rev().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

// ───────────────────────────── conversion ─────────────────────────────

fn affine(t: usvg::Transform) -> Affine {
    Affine { a: t.sx as f64, b: t.ky as f64, c: t.kx as f64, d: t.sy as f64, e: t.tx as f64, f: t.ty as f64 }
}

/// JSON number rounded to 3 decimals (0 for non-finite values).
fn num(v: f64) -> Value {
    if !v.is_finite() {
        return json!(0);
    }
    props::num_value((v * 1000.0).round() / 1000.0)
}

fn hex(c: usvg::Color, opacity: f64) -> String {
    Rgba::new(c.red, c.green, c.blue, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8).to_hex()
}

fn blend_name(b: usvg::BlendMode) -> Option<&'static str> {
    use usvg::BlendMode as B;
    Some(match b {
        B::Normal => return None,
        B::Multiply => "multiply",
        B::Screen => "screen",
        B::Overlay => "overlay",
        B::Darken => "darken",
        B::Lighten => "lighten",
        B::ColorDodge => "color-dodge",
        B::ColorBurn => "color-burn",
        B::HardLight => "hard-light",
        B::SoftLight => "soft-light",
        B::Difference => "difference",
        B::Exclusion => "exclusion",
        B::Hue => "hue",
        B::Saturation => "saturation",
        B::Color => "color",
        B::Luminosity => "luminosity",
    })
}

fn spread(s: usvg::SpreadMethod) -> &'static str {
    match s {
        usvg::SpreadMethod::Pad => "pad",
        usvg::SpreadMethod::Reflect => "reflect",
        usvg::SpreadMethod::Repeat => "repeat",
    }
}

/// Rotation (degrees), x scale, y scale (negative = mirrored) and skew of a
/// matrix, such that its linear part = rotate · skew · scale.
fn decompose(m: &Affine) -> (f64, f64, f64, f64) {
    let sx = (m.a * m.a + m.b * m.b).sqrt();
    if sx < 1e-12 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let rot = m.b.atan2(m.a).to_degrees();
    let sy = m.det() / sx;
    let skew = (m.a * m.c + m.b * m.d) / (sx * sx);
    (rot, sx, sy, skew)
}

/// True when `m` scales unevenly or skews (strokes/radii cannot follow exactly).
fn uneven(m: &Affine) -> bool {
    let (_, sx, sy, skew) = decompose(m);
    (sx - sy.abs()).abs() > 0.01 * sx.max(sy.abs()) || skew.abs() > 0.01
}

fn path_data(path: &usvg::tiny_skia_path::Path, ts: &Affine) -> String {
    let mut d = PathData::new();
    let pt = |p: usvg::tiny_skia_path::Point| ts.apply(p.x as f64, p.y as f64);
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                let (x, y) = pt(p);
                d.move_to(x, y);
            }
            PathSegment::LineTo(p) => {
                let (x, y) = pt(p);
                d.line_to(x, y);
            }
            PathSegment::QuadTo(p1, p) => {
                let ((x1, y1), (x, y)) = (pt(p1), pt(p));
                d.quad_to(x1, y1, x, y);
            }
            PathSegment::CubicTo(p1, p2, p) => {
                let ((x1, y1), (x2, y2), (x, y)) = (pt(p1), pt(p2), pt(p));
                d.cubic_to(x1, y1, x2, y2, x, y);
            }
            PathSegment::Close => d.close(),
        }
    }
    d.finish()
}

fn first_color(paint: &usvg::Paint, opacity: f64) -> Value {
    let stop = match paint {
        usvg::Paint::Color(c) => return json!(hex(*c, opacity)),
        usvg::Paint::LinearGradient(g) => g.stops().first().map(|s| (s.color(), s.opacity().get() as f64)),
        usvg::Paint::RadialGradient(g) => g.stops().first().map(|s| (s.color(), s.opacity().get() as f64)),
        usvg::Paint::Pattern(_) => None,
    };
    match stop {
        Some((c, o)) => json!(hex(c, o * opacity)),
        None => json!(hex(usvg::Color::new_rgb(128, 128, 128), opacity)),
    }
}

/// Make a clip shape an opaque white mask shape (recursively).
fn whiten(node: &mut Value) {
    let Some(m) = node.as_object_mut() else { return };
    match m.get("type").and_then(Value::as_str) {
        Some("group") => {
            if let Some(Value::Array(kids)) = m.get_mut("children") {
                for k in kids {
                    whiten(k);
                }
            }
        }
        Some("image") => {}
        _ => {
            m.insert("fill".into(), json!("#ffffff"));
            m.remove("stroke");
        }
    }
    m.remove("opacity");
    m.remove("blend");
}

/// Put an anonymous wrapper group's opacity and blend mode on its only child.
/// False (keep the group) when the child has its own blend mode: the wrapper's
/// opacity or blend isolates it (it mixes only with the wrapper's content), so
/// moving them onto the child would blend it with the backdrop instead.
fn fold_into(node: &mut Value, opacity: f64, blend: Option<&str>) -> bool {
    let Some(m) = node.as_object_mut() else { return false };
    if m.contains_key("blend") {
        return false;
    }
    if opacity < 0.999 {
        let own = m.get("opacity").and_then(Value::as_f64).unwrap_or(1.0);
        m.insert("opacity".into(), num(own * opacity));
    }
    if let Some(b) = blend {
        m.insert("blend".into(), json!(b));
    }
    true
}

struct Conv {
    prefix: String,
    texts: Vec<TextInfo>,
    used: HashSet<String>,
    warnings: Vec<String>,
    images: Vec<ImportedImage>,
    count: usize,
    truncated: bool,
    /// usvg text nodes outlined (fonts were available).
    outlined: usize,
}

impl Conv {
    fn warn(&mut self, msg: impl Into<String>) {
        push_unique(&mut self.warnings, msg.into());
    }

    /// A fresh readable id from `base` (an SVG id or a kind).
    fn claim(&mut self, base: &str) -> String {
        let base = ids::slugify(base);
        let id = ids::unique_id(&base, |c| self.used.contains(c));
        self.used.insert(id.clone());
        id
    }

    /// (id, name): SVG ids become both; anonymous nodes get an id from their kind.
    fn ids_for(&mut self, svg_id: &str, kind: &str) -> (String, Option<String>) {
        if svg_id.trim().is_empty() {
            (self.claim(kind), None)
        } else {
            (self.claim(svg_id), Some(svg_id.to_string()))
        }
    }

    /// Count one more node; false (and a warning, once) past [`MAX_NODES`].
    fn room(&mut self) -> bool {
        if self.count >= MAX_NODES {
            if !self.truncated {
                self.truncated = true;
                self.warn(format!("the SVG has more than {MAX_NODES} elements; the rest was skipped"));
            }
            return false;
        }
        self.count += 1;
        true
    }

    /// Index of the text whose placeholder marker this path is.
    fn marker_index(&self, p: &usvg::Path) -> Option<usize> {
        match p.fill()?.paint() {
            usvg::Paint::LinearGradient(lg) => lg.id().strip_prefix(self.prefix.as_str())?.parse().ok(),
            _ => None,
        }
    }

    /// Index of the text a placeholder group stands for.
    fn placeholder(&self, g: &usvg::Group) -> Option<usize> {
        g.children().iter().find_map(|c| match c {
            usvg::Node::Path(p) => self.marker_index(p),
            _ => None,
        })
    }

    fn children(&mut self, g: &usvg::Group, ts: Affine, depth: usize) -> Vec<Value> {
        let mut out = Vec::new();
        if depth > MAX_TREE_DEPTH {
            self.warn("groups nest too deeply; the innermost content was skipped");
            return out;
        }
        for child in g.children() {
            match child {
                usvg::Node::Group(cg) => self.group(cg, ts, depth, &mut out),
                usvg::Node::Path(p) => {
                    if let Some(v) = self.path(p, ts) {
                        out.push(v);
                    }
                }
                usvg::Node::Image(img) => self.image(img, ts, depth, None, &mut out),
                usvg::Node::Text(t) => self.outlined_text(t, ts, depth, &mut out),
            }
        }
        out
    }

    fn group(&mut self, g: &usvg::Group, ts: Affine, depth: usize, out: &mut Vec<Value>) {
        let gts = ts.mul(&affine(g.transform()));
        if let Some(n) = self.placeholder(g) {
            if let Some(v) = self.text(n, g, gts) {
                out.push(v);
            }
            return;
        }
        let opacity = g.opacity().get() as f64;
        let blend = blend_name(g.blend_mode());
        let plain = opacity >= 0.999 && blend.is_none() && g.clip_path().is_none() && g.mask().is_none() && g.filters().is_empty();
        // usvg wraps each <image> in a group carrying the element's id and placement
        if let [usvg::Node::Image(img)] = g.children() {
            if plain {
                self.image(img, gts, depth, Some(g.id()), out);
                return;
            }
        }
        if g.mask().is_some() {
            self.warn("masks are not imported; masked content is shown unmasked");
        }
        if !g.filters().is_empty() {
            self.warn("filters (blur, shadows…) are not imported; add blur or shadow props with edit");
        }
        let mut kids = self.children(g, gts, depth + 1);
        if kids.is_empty() {
            return;
        }
        let clip = g.clip_path().and_then(|c| self.clip(c, gts, depth));
        if g.id().trim().is_empty() && clip.is_none() {
            let folded = match kids.as_mut_slice() {
                _ if opacity >= 0.999 && blend.is_none() => true,
                [only] => fold_into(only, opacity, blend),
                _ => false,
            };
            if folded {
                out.extend(kids);
                return;
            }
        }
        if !self.room() {
            return;
        }
        let (id, name) = self.ids_for(g.id(), "group");
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("type".into(), json!("group"));
        if let Some(name) = name {
            m.insert("name".into(), json!(name));
        }
        if opacity < 0.999 {
            m.insert("opacity".into(), num(opacity));
        }
        if let Some(b) = blend {
            m.insert("blend".into(), json!(b));
        }
        if let Some(c) = clip {
            m.insert("mask".into(), json!(true));
            kids.insert(0, c);
        }
        m.insert("children".into(), Value::Array(kids));
        out.push(Value::Object(m));
    }

    /// A clip path as the first child of a mask group: its shapes, filled opaque white.
    fn clip(&mut self, c: &usvg::ClipPath, ts: Affine, depth: usize) -> Option<Value> {
        if c.clip_path().is_some() {
            self.warn("nested clip paths were simplified to the innermost one");
        }
        let root = c.root();
        let cts = ts.mul(&affine(c.transform())).mul(&affine(root.transform()));
        let mut kids = self.children(root, cts, depth + 1);
        if kids.is_empty() {
            self.warn("an empty clip path was ignored");
            return None;
        }
        for k in &mut kids {
            whiten(k);
        }
        if !self.room() {
            return None;
        }
        let id = self.claim(if c.id().is_empty() { "clip" } else { c.id() });
        Some(json!({"id": id, "type": "group", "name": "clip", "children": kids}))
    }

    fn path(&mut self, p: &usvg::Path, ts: Affine) -> Option<Value> {
        if self.marker_index(p).is_some() || !p.is_visible() || (p.fill().is_none() && p.stroke().is_none()) {
            return None;
        }
        let d = path_data(p.data(), &ts);
        if d.is_empty() || !self.room() {
            return None;
        }
        let (id, name) = self.ids_for(p.id(), "path");
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("type".into(), json!("path"));
        if let Some(name) = name {
            m.insert("name".into(), json!(name));
        }
        m.insert("d".into(), json!(d));
        match p.fill() {
            Some(f) => {
                let paint = self.paint(f.paint(), f.opacity().get() as f64, &ts);
                m.insert("fill".into(), paint);
                if f.rule() == usvg::FillRule::EvenOdd {
                    m.insert("fill_rule".into(), json!("evenodd"));
                }
            }
            None => {
                m.insert("fill".into(), json!("none"));
            }
        }
        if let Some(s) = p.stroke() {
            let stroke = self.stroke(s, &ts);
            m.insert("stroke".into(), stroke);
        }
        Some(Value::Object(m))
    }

    fn paint(&mut self, paint: &usvg::Paint, opacity: f64, ts: &Affine) -> Value {
        let stops = |list: &[usvg::Stop]| -> Value {
            Value::Array(list.iter().map(|s| json!([num(s.offset().get() as f64), hex(s.color(), s.opacity().get() as f64 * opacity)])).collect())
        };
        match paint {
            usvg::Paint::Color(c) => json!(hex(*c, opacity)),
            usvg::Paint::LinearGradient(lg) => {
                let g = ts.mul(&affine(lg.transform()));
                let (x1, y1) = (lg.x1() as f64, lg.y1() as f64);
                let v = (lg.x2() as f64 - x1, lg.y2() as f64 - y1);
                let p1 = g.apply(x1, y1);
                // keep the iso-colour lines parallel to their transformed direction
                // (exact under skew and non-uniform scale)
                let u = g.apply_vec(v.0, v.1);
                let along = g.apply_vec(-v.1, v.0);
                let nn = along.0 * along.0 + along.1 * along.1;
                let w = if nn > 1e-12 {
                    let k = (u.0 * along.0 + u.1 * along.1) / nn;
                    (u.0 - k * along.0, u.1 - k * along.1)
                } else {
                    u
                };
                json!({
                    "type": "linear", "units": "user", "spread": spread(lg.spread_method()),
                    "x1": num(p1.0), "y1": num(p1.1), "x2": num(p1.0 + w.0), "y2": num(p1.1 + w.1),
                    "stops": stops(lg.stops()),
                })
            }
            usvg::Paint::RadialGradient(rg) => {
                let g = ts.mul(&affine(rg.transform()));
                if uneven(&g) {
                    self.warn("radial gradients stretched by a transform were made circular");
                }
                let c = g.apply(rg.cx() as f64, rg.cy() as f64);
                let f = g.apply(rg.fx() as f64, rg.fy() as f64);
                json!({
                    "type": "radial", "units": "user", "spread": spread(rg.spread_method()),
                    "cx": num(c.0), "cy": num(c.1), "r": num(rg.r().get() as f64 * g.scale_factor()), "fx": num(f.0), "fy": num(f.1),
                    "stops": stops(rg.stops()),
                })
            }
            usvg::Paint::Pattern(_) => {
                self.warn("pattern fills are not imported; grey was used instead");
                json!(hex(usvg::Color::new_rgb(128, 128, 128), opacity))
            }
        }
    }

    fn stroke(&mut self, s: &usvg::Stroke, ts: &Affine) -> Value {
        if uneven(ts) {
            self.warn("strokes under non-uniform scaling were given uniform widths");
        }
        let k = ts.scale_factor();
        let mut m = Map::new();
        let color = self.paint(s.paint(), s.opacity().get() as f64, ts);
        m.insert("color".into(), color);
        m.insert("width".into(), num(s.width().get() as f64 * k));
        let cap = match s.linecap() {
            usvg::LineCap::Butt => "butt",
            usvg::LineCap::Round => "round",
            usvg::LineCap::Square => "square",
        };
        m.insert("cap".into(), json!(cap));
        let join = match s.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => "miter",
            usvg::LineJoin::Round => "round",
            usvg::LineJoin::Bevel => "bevel",
        };
        m.insert("join".into(), json!(join));
        if let Some(dash) = s.dasharray() {
            m.insert("dash".into(), Value::Array(dash.iter().map(|d| num(*d as f64 * k)).collect()));
            if s.dashoffset() != 0.0 {
                m.insert("dash_offset".into(), num(s.dashoffset() as f64 * k));
            }
        }
        Value::Object(m)
    }

    fn image(&mut self, img: &usvg::Image, ts: Affine, depth: usize, svg_id: Option<&str>, out: &mut Vec<Value>) {
        if !img.is_visible() {
            return;
        }
        let (mime, data) = match img.kind() {
            usvg::ImageKind::JPEG(d) => ("image/jpeg", d),
            usvg::ImageKind::PNG(d) => ("image/png", d),
            usvg::ImageKind::GIF(d) => ("image/gif", d),
            usvg::ImageKind::WEBP(d) => ("image/webp", d),
            usvg::ImageKind::SVG(tree) => {
                // an embedded SVG becomes vector nodes too
                let root = tree.root();
                let kids = self.children(root, ts.mul(&affine(root.transform())), depth + 1);
                if kids.is_empty() || !self.room() {
                    return;
                }
                let (id, name) = self.ids_for(svg_id.unwrap_or(""), "svg-image");
                let mut m = Map::new();
                m.insert("id".into(), json!(id));
                m.insert("type".into(), json!("group"));
                if let Some(name) = name {
                    m.insert("name".into(), json!(name));
                }
                m.insert("children".into(), Value::Array(kids));
                out.push(Value::Object(m));
                return;
            }
        };
        if !self.room() {
            return;
        }
        let size = img.size();
        let (w, h) = (size.width() as f64, size.height() as f64);
        let (rot, sx, sy, skew) = decompose(&ts);
        if skew.abs() > 1e-3 {
            self.warn("skewed images were imported without the skew");
        }
        let (id, name) = self.ids_for(svg_id.unwrap_or(""), "image");
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("type".into(), json!("image"));
        if let Some(name) = name {
            m.insert("name".into(), json!(name));
        }
        m.insert("asset".into(), json!(""));
        m.insert("x".into(), num(ts.e));
        m.insert("y".into(), num(ts.f));
        if rot.abs() < 1e-6 && sx > 0.0 && sy > 0.0 {
            m.insert("w".into(), num(w * sx));
            m.insert("h".into(), num(h * sy));
        } else {
            m.insert("w".into(), num(w));
            m.insert("h".into(), num(h));
            m.insert("rotate".into(), num(rot));
            m.insert("scale_x".into(), num(sx));
            m.insert("scale_y".into(), num(sy));
            m.insert("pivot".into(), json!([0, 0]));
        }
        self.images.push(ImportedImage { node_id: id, mime: mime.to_string(), data: data.to_vec() });
        out.push(Value::Object(m));
    }

    /// A text placeholder group → a kaer text node.
    fn text(&mut self, n: usize, g: &usvg::Group, ts: Affine) -> Option<Value> {
        let info = self.texts.get(n)?.clone();
        let carrier = g.children().iter().find_map(|c| match c {
            usvg::Node::Path(p) if self.marker_index(p).is_none() => Some(p),
            _ => None,
        })?;
        if !carrier.is_visible() || (carrier.fill().is_none() && carrier.stroke().is_none()) || !self.room() {
            return None;
        }
        let label = cut(&info.content.replace('\n', " "), 40);
        if g.clip_path().is_some() || g.mask().is_some() || !g.filters().is_empty() {
            self.warn(format!("text \"{label}\": clip paths, masks and filters on text are not imported"));
        }
        let top = info.baseline - info.size * TEXT_ASCENT;
        let (x, y) = ts.apply(info.x, top);
        let (rot, sx, sy, skew) = decompose(&ts);
        if skew.abs() > 1e-3 {
            self.warn(format!("text \"{label}\" is skewed; imported without the skew"));
        }
        let uniform = sy > 0.0 && (sx - sy).abs() <= 1e-6 * sx.max(1.0);
        let k = if uniform { sx } else { 1.0 };
        let name = if info.id.is_empty() { cut(&info.content.replace('\n', " "), 32) } else { info.id.clone() };
        let id = self.claim(if info.id.is_empty() { "text" } else { &info.id });
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("type".into(), json!("text"));
        m.insert("name".into(), json!(name));
        m.insert("text".into(), json!(info.content));
        m.insert("x".into(), num(x));
        m.insert("y".into(), num(y));
        m.insert("size".into(), num(info.size * k));
        if let Some(f) = &info.family {
            m.insert("font".into(), json!(f));
        }
        if info.weight != 400 {
            m.insert("weight".into(), json!(info.weight));
        }
        if info.italic {
            m.insert("italic".into(), json!(true));
        }
        if info.align != "start" {
            m.insert("align".into(), json!(info.align));
        }
        m.insert("line_height".into(), num(info.line_height));
        if info.letter_spacing != 0.0 {
            m.insert("letter_spacing".into(), num(info.letter_spacing * k));
        }
        if rot.abs() > 1e-6 || !uniform {
            m.insert("rotate".into(), num(rot));
            if !uniform {
                m.insert("scale_x".into(), num(sx));
                m.insert("scale_y".into(), num(sy));
            }
            m.insert("pivot".into(), json!([0, 0]));
        }
        let fill = match carrier.fill() {
            Some(f) => {
                if !matches!(f.paint(), usvg::Paint::Color(_)) {
                    // gradients were laid out on the placeholder's box: keep their first colour
                    self.warn(format!("text \"{label}\": gradient or pattern fill replaced by one colour"));
                }
                first_color(f.paint(), f.opacity().get() as f64)
            }
            None => json!("none"),
        };
        m.insert("fill".into(), fill);
        if let Some(s) = carrier.stroke() {
            let mut stroke = self.stroke(s, &Affine::scale(k, k));
            if !matches!(s.paint(), usvg::Paint::Color(_)) {
                stroke["color"] = first_color(s.paint(), s.opacity().get() as f64);
            }
            m.insert("stroke".into(), stroke);
        }
        let opacity = g.opacity().get() as f64;
        if opacity < 0.999 {
            m.insert("opacity".into(), num(opacity));
        }
        if let Some(b) = blend_name(g.blend_mode()) {
            m.insert("blend".into(), json!(b));
        }
        Some(Value::Object(m))
    }

    /// Text usvg outlined with fonts → a group of glyph paths.
    fn outlined_text(&mut self, t: &usvg::Text, ts: Affine, depth: usize, out: &mut Vec<Value>) {
        let flat = t.flattened();
        let kids = self.children(flat, ts.mul(&affine(flat.transform())), depth + 1);
        if kids.is_empty() {
            return;
        }
        self.outlined += 1;
        if !self.room() {
            return;
        }
        let (id, name) = self.ids_for(t.id(), "text");
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("type".into(), json!("group"));
        m.insert("name".into(), json!(name.unwrap_or_else(|| "text".into())));
        m.insert("children".into(), Value::Array(kids));
        out.push(Value::Object(m));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unstyled_text_uses_the_default_sans_family() {
        let mut db = usvg::fontdb::Database::new();
        db.set_sans_serif_family("Kaer Sans");
        let opts = ImportOptions { fontdb: Some(Arc::new(db)), ..ImportOptions::default() };
        assert_eq!(usvg_options(&opts).font_family, "Kaer Sans");
        // No fonts given: fontdb's own sans default, never usvg's Times.
        let plain = usvg_options(&ImportOptions::default()).font_family;
        assert_eq!(plain, usvg::fontdb::Database::new().family_name(&usvg::fontdb::Family::SansSerif));
        assert_ne!(plain, "Times New Roman");
    }

    #[test]
    fn lengths() {
        assert_eq!(parse_length("12", 16.0, 0.0), Some(12.0));
        assert_eq!(parse_length("1.5em", 20.0, 0.0), Some(30.0));
        assert_eq!(parse_length("12pt", 16.0, 0.0), Some(16.0));
        assert_eq!(parse_length("2rem", 10.0, 0.0), Some(32.0));
        assert_eq!(parse_length("50%", 16.0, 200.0), Some(100.0));
        assert_eq!(parse_length("1e2", 16.0, 0.0), Some(100.0));
        assert_eq!(parse_length("wide", 16.0, 0.0), None);
    }

    #[test]
    fn selectors() {
        let s = Selector::parse("text.title#a").unwrap();
        assert_eq!((s.tag.as_deref(), s.id.as_deref(), s.classes.len()), (Some("text"), Some("a"), 1));
        assert!(Selector::parse("g > text").is_none());
        assert!(Selector::parse(".a.b").is_some());
        assert!(Selector::parse("a..b").is_none());
    }

    #[test]
    fn spaces() {
        assert_eq!(clean_space("  Hello \n  world ", false), "Hello world");
        assert_eq!(clean_space(" a\tb ", true), " a b ");
    }

    #[test]
    fn near_svg_input_is_repaired() {
        let s = fix_source("<rect width='10' height='10'/>").unwrap();
        assert!(s.starts_with("<svg"));
        let s = fix_source("<svg xmlns='http://www.w3.org/2000/svg'><use xlink:href='#a'/></svg>").unwrap();
        assert!(s.contains("xmlns:xlink"));
        let s = fix_source("Here you go:\n```svg\n<svg viewBox='0 0 10 10'><rect width='5' height='5'/></svg>\n```").unwrap();
        assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
        let s = fix_source("<html><body><p>x</p><svg viewBox='0 0 1 1'><circle r='1'/></svg></body></html>").unwrap();
        assert!(s.starts_with("<svg"));
        let s = fix_source("<svg><text>a&nbsp;b</text></svg>").unwrap();
        assert!(s.contains("&#160;"));
        assert!(fix_source("<svg><path d='M0 0'></svg>").is_err());
        assert!(fix_source("<svg><text>&bogus;</text></svg>").is_err());
    }

    #[test]
    fn viewport_sizes() {
        let doc = parse_doc("<svg viewBox='0 0 300 150' width='10'/>").unwrap();
        assert_eq!(viewport(&doc.root_element()), (300.0, 150.0));
        let doc = parse_doc("<svg width='40pt' height='20'/>").unwrap();
        let (w, h) = viewport(&doc.root_element());
        assert!((w - 53.333).abs() < 0.01 && h == 20.0);
    }
}
