//! The render / library / export / job / review / film examples in
//! docs/TOOLS.md and in the guide validate against the catalog schemas.

use kaer_engine::catalog::tool;
use kaer_engine::guide::{guide, TOPICS};
use serde_json::Value;

const TOOLS_MD: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/TOOLS.md"));
const MINE: &[&str] = &["render", "library", "export", "job", "review", "film"];

/// `(heading or fence tool, info string, body)` of every fenced block.
fn blocks(text: &str, by_heading: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut fence: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some((name, body)) = fence.as_mut() {
            if line.trim_start().starts_with("```") {
                out.push((name.clone(), std::mem::take(body)));
                fence = None;
            } else {
                body.push_str(line);
                body.push('\n');
            }
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            heading = h.trim().to_string();
        } else if let Some(info) = line.trim_start().strip_prefix("```") {
            let mut words = info.split_whitespace();
            if words.next() == Some("json") {
                let name = if by_heading { heading.clone() } else { words.next().unwrap_or("").to_string() };
                fence = Some((name, String::new()));
            }
        }
    }
    out
}

/// One JSON value per non-empty line, `//` comments after the value removed.
fn values(body: &str) -> Vec<Value> {
    body.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut end = l.len();
            if let Some(i) = l.rfind("} ") {
                if l[i + 1..].trim_start().starts_with("//") {
                    end = i + 1;
                }
            }
            serde_json::from_str(&l[..end]).unwrap_or_else(|e| panic!("bad JSON ({e}): {l}"))
        })
        .collect()
}

fn check(origin: &str, name: &str, body: &str) -> usize {
    let def = tool(name).unwrap_or_else(|| panic!("{origin}: unknown tool {name}"));
    let vals = values(body);
    for v in &vals {
        if let Err(e) = def.check(v) {
            panic!("{origin}: {name} example fails the schema: {}\n{v}", e.to_line());
        }
    }
    vals.len()
}

#[test]
fn tools_md_examples_validate() {
    let mut counts = std::collections::BTreeMap::new();
    for (heading, body) in blocks(TOOLS_MD, true) {
        if MINE.contains(&heading.as_str()) {
            *counts.entry(heading.clone()).or_insert(0) += check("TOOLS.md", &heading, &body);
        }
    }
    for name in MINE {
        assert!(counts.get(*name).copied().unwrap_or(0) >= 4, "few TOOLS.md examples for {name}: {counts:?}");
    }
    assert!(counts["library"] >= 10 && counts["export"] >= 8, "{counts:?}");
}

#[test]
fn guide_examples_validate() {
    let mut n = 0;
    for t in TOPICS {
        let text = guide(Some(t)).unwrap();
        for (name, body) in blocks(&text, false) {
            if MINE.contains(&name.as_str()) {
                n += check(&format!("guide {t}"), &name, &body);
            }
        }
    }
    assert!(n >= 10, "only {n} guide examples for the media tools");
}

#[test]
fn catalog_stays_small() {
    let bytes = serde_json::to_string(&kaer_engine::catalog::catalog_json()).unwrap().len();
    assert!(bytes < 40_000, "catalog JSON is {bytes} bytes");
}
