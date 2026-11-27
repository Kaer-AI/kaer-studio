//! Portable SVG: the scene's SVG with every image asset and paint layer
//! inlined as a `data:` URI, so the file opens anywhere on its own.

use crate::projects::ProjectAssets;
use base64::Engine as _;
use kaer_core::model::Scene;
use kaer_render::{scene_svg_ext, AssetSource, Renderer, SvgExtras, SvgOptions};

const ASSET_HREF: &str = "href=\"kaer:asset/";
const LAYER_HREF: &str = "href=\"kaer:layer/";

/// SVG of an evaluated scene with assets and layers inlined. `size` overrides
/// the document's width/height (the viewBox stays). Returns the markup and
/// one warning per asset that could not be embedded.
pub(crate) fn portable_svg(renderer: &Renderer, scene: &Scene, assets: &ProjectAssets, size: Option<(u32, u32)>, transparent: bool) -> (String, Vec<String>) {
    let opts = SvgOptions { background: !transparent, ..SvgOptions::default() };
    let svg = scene_svg_ext(scene, &opts, &SvgExtras::default());
    let mut warnings = Vec::new();
    let svg = inline_hrefs(&svg, |kind, key| match kind {
        Href::Asset => match assets.asset_bytes(key) {
            Some(bytes) => Some(data_uri(sniff_mime(&bytes), &bytes)),
            None => {
                warnings.push(format!("asset {key} is missing and was left out"));
                None
            }
        },
        Href::Layer => {
            let (node, cel) = key.rsplit_once('/')?;
            let cel: u32 = cel.parse().ok()?;
            let n = scene.nodes.get(&percent_decode(node))?;
            match renderer.layer_png(n, cel, assets) {
                Ok(png) => Some(data_uri("image/png", &png)),
                Err(e) => {
                    warnings.push(format!("paint layer {} could not be embedded: {}", n.id, e.message));
                    None
                }
            }
        }
    });
    let svg = match size {
        Some(s) => with_size(&svg, s),
        None => svg,
    };
    (svg, warnings)
}

/// Which kind of `kaer:` href.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Href {
    Asset,
    Layer,
}

/// Replace every `href="kaer:asset/…"` / `href="kaer:layer/…"` with what
/// `resolve` returns (an empty href when it returns `None`). One linear pass.
fn inline_hrefs(svg: &str, mut resolve: impl FnMut(Href, &str) -> Option<String>) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    loop {
        let a = rest.find(ASSET_HREF).map(|i| (i, Href::Asset, ASSET_HREF.len()));
        let l = rest.find(LAYER_HREF).map(|i| (i, Href::Layer, LAYER_HREF.len()));
        let next = match (a, l) {
            (Some(x), Some(y)) => Some(if x.0 < y.0 { x } else { y }),
            (x, y) => x.or(y),
        };
        let Some((at, kind, len)) = next else { break };
        let body = &rest[at + len..];
        let Some(end) = body.find('"') else { break };
        out.push_str(&rest[..at]);
        out.push_str("href=\"");
        if let Some(uri) = resolve(kind, &body[..end]) {
            out.push_str(&uri);
        }
        out.push('"');
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `data:<mime>;base64,<bytes>`.
fn data_uri(mime: &str, bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut s = String::with_capacity(b64.len() + mime.len() + 13);
    s.push_str("data:");
    s.push_str(mime);
    s.push_str(";base64,");
    s.push_str(&b64);
    s
}

/// The MIME type of image bytes (PNG when unknown; SVG by its first tag).
fn sniff_mime(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(f) => f.to_mime_type(),
        Err(_) if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<') => "image/svg+xml",
        Err(_) => "image/png",
    }
}

/// Decode `%XX` escapes (node ids in layer hrefs).
fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' { s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Set the root `<svg>` width/height attributes (the viewBox keeps the scale).
fn with_size(svg: &str, size: (u32, u32)) -> String {
    let Some(head_end) = svg.find('>') else { return svg.to_string() };
    let head = &svg[..head_end];
    let head = set_attr(head, "width", size.0);
    let head = set_attr(&head, "height", size.1);
    format!("{head}{}", &svg[head_end..])
}

fn set_attr(head: &str, name: &str, value: u32) -> String {
    let key = format!(" {name}=\"");
    match head.find(&key) {
        Some(i) => {
            let start = i + key.len();
            match head[start..].find('"') {
                Some(len) => format!("{}{value}{}", &head[..start], &head[start + len..]),
                None => head.to_string(),
            }
        }
        None => format!("{head}{key}{value}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlines_both_kinds_in_one_pass() {
        let svg = r#"<svg width="10" height="5"><image href="kaer:asset/abc"/><image href="kaer:layer/paint-1/0"/><image href="kaer:asset/zz"/></svg>"#;
        let out = inline_hrefs(svg, |k, key| match (k, key) {
            (Href::Asset, "abc") => Some("data:A".into()),
            (Href::Layer, "paint-1/0") => Some("data:L".into()),
            _ => None,
        });
        assert_eq!(out, r#"<svg width="10" height="5"><image href="data:A"/><image href="data:L"/><image href=""/></svg>"#);
        assert_eq!(with_size(&out, (20, 10)).split('>').next().unwrap(), r#"<svg width="20" height="10""#);
        assert_eq!(percent_decode("a%2Db"), "a-b");
        assert_eq!(sniff_mime(b"  <svg/>"), "image/svg+xml");
    }
}
