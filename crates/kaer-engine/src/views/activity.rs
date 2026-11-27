//! `GET /api/activity`: recent history across scenes (and projects), newest
//! first, without op payloads.

use crate::engine::Engine;
use crate::sessions::Session;
use kaer_core::Result;
use kaer_store::{HistoryQuery, TxnKind, TxnSummary};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Default page size.
pub const DEFAULT_LIMIT: usize = 50;
/// Largest page.
pub const MAX_LIMIT: usize = 200;
/// Rows scanned per project when paging across projects by time.
const SCAN_CAP: usize = 2_000;

/// Agent colours by session id, then by name, from the live session list.
struct Colors {
    by_session: HashMap<String, String>,
    by_name: HashMap<String, String>,
}

impl Colors {
    fn new(sessions: &[Session]) -> Colors {
        let mut by_session = HashMap::new();
        let mut by_name = HashMap::new();
        for s in sessions {
            if let Some(c) = &s.color {
                by_session.insert(s.id.clone(), c.clone());
                by_name.entry(s.name.clone()).or_insert_with(|| c.clone());
            }
        }
        Colors { by_session, by_name }
    }

    fn of(&self, t: &TxnSummary) -> Option<&String> {
        if t.author_kind == "person" {
            return None;
        }
        t.session.as_ref().and_then(|s| self.by_session.get(s)).or_else(|| self.by_name.get(&t.author))
    }
}

fn kind_str(k: TxnKind) -> &'static str {
    match k {
        TxnKind::Do => "do",
        TxnKind::Undo => "undo",
        TxnKind::Redo => "redo",
    }
}

fn row(project: &str, t: &TxnSummary, colors: &Colors) -> Value {
    json!({
        "id": t.id,
        "project": project,
        "scene": t.scene,
        "author": t.author,
        "author_kind": t.author_kind,
        "session": t.session,
        "kind": kind_str(t.kind),
        "summary": t.summary,
        "rev": t.rev,
        "at": t.created_ms,
        "undo_of": t.undo_of,
        "undone_by": t.undone_by,
        "color": colors.of(t),
    })
}

impl Engine {
    /// `GET /api/activity`: `{activity: [{id, project, scene, author, author_kind,
    /// session, kind (do|undo|redo), summary, rev, at (ms), undo_of, undone_by,
    /// color}], next}`, newest first. With a project, `before` is a change id
    /// (rows with smaller ids); across all projects (`None`) it is a time in ms
    /// (rows older than it); time pages never split a millisecond, so they can
    /// be a little shorter than `limit` (or longer, when more than `limit`
    /// changes share one). `next` is the cursor for the following page, or
    /// `null` at the end. Agent colours come from live sessions.
    pub fn activity(&self, project: Option<&str>, limit: usize, before: Option<i64>) -> Result<Value> {
        let limit = if limit == 0 { DEFAULT_LIMIT } else { limit.min(MAX_LIMIT) };
        let colors = Colors::new(&self.sessions().list());
        match project {
            Some(key) => {
                let p = self.find_project(key).map_err(|e| e.at("project"))?;
                let rows = p.store.history(&HistoryQuery { before, limit, ..HistoryQuery::default() })?;
                let next = if rows.len() == limit { rows.last().map(|t| t.id) } else { None };
                let out: Vec<Value> = rows.iter().map(|t| row(&p.slug, t, &colors)).collect();
                Ok(json!({ "activity": out, "next": next }))
            }
            None => {
                let mut all: Vec<(String, TxnSummary)> = Vec::new();
                for slug in self.workspace().project_slugs()? {
                    let Ok(p) = self.project(&slug) else { continue };
                    for t in recent_before(&p.store, before, limit)? {
                        all.push((slug.clone(), t));
                    }
                }
                all.sort_by(|a, b| b.1.created_ms.cmp(&a.1.created_ms).then_with(|| a.0.cmp(&b.0)).then_with(|| b.1.id.cmp(&a.1.id)));
                let next = match page_by_time(&mut all, limit) {
                    Page::End => None,
                    Page::Next(n) => Some(n),
                    Page::Tie(ms) => {
                        // More than `limit` rows share one millisecond: return all of them.
                        all.clear();
                        for slug in self.workspace().project_slugs()? {
                            let Ok(p) = self.project(&slug) else { continue };
                            for t in rows_at(&p.store, ms)? {
                                all.push((slug.clone(), t));
                            }
                        }
                        all.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.id.cmp(&a.1.id)));
                        Some(ms)
                    }
                };
                let out: Vec<Value> = all.iter().map(|(slug, t)| row(slug, t, &colors)).collect();
                Ok(json!({ "activity": out, "next": next }))
            }
        }
    }
}

/// How a time-ordered page ends.
#[derive(Debug, PartialEq)]
enum Page {
    /// No more rows.
    End,
    /// The next page is the rows older than this ms.
    Next(i64),
    /// The first `limit + 1` rows all share this ms.
    Tie(i64),
}

/// Cut the newest-first `rows` to one page that never splits a millisecond,
/// so the exclusive `before` cursor neither skips nor repeats rows (a page can
/// be a little shorter than `limit`).
fn page_by_time<T>(rows: &mut Vec<(T, TxnSummary)>, limit: usize) -> Page {
    if rows.len() <= limit {
        return Page::End;
    }
    let cut = rows[limit].1.created_ms;
    let keep = rows.iter().take(limit).take_while(|r| r.1.created_ms > cut).count();
    if keep == 0 {
        return Page::Tie(cut);
    }
    rows.truncate(keep);
    Page::Next(cut + 1)
}

/// Every row of one project made at `ms` (bounded by the scan cap).
fn rows_at(store: &kaer_store::Project, ms: i64) -> Result<Vec<TxnSummary>> {
    let mut out = Vec::new();
    let mut cursor: Option<i64> = None;
    let mut scanned = 0usize;
    loop {
        let page = store.history(&HistoryQuery { before: cursor, limit: MAX_LIMIT, ..HistoryQuery::default() })?;
        let Some(last) = page.last() else { break };
        cursor = Some(last.id);
        scanned += page.len();
        let full = page.len() == MAX_LIMIT;
        for t in page {
            if t.created_ms == ms {
                out.push(t);
            } else if t.created_ms < ms {
                return Ok(out);
            }
        }
        if !full || scanned >= SCAN_CAP {
            break;
        }
    }
    Ok(out)
}

/// Up to `limit + 1` newest rows of one project older than `before` ms.
fn recent_before(store: &kaer_store::Project, before: Option<i64>, limit: usize) -> Result<Vec<TxnSummary>> {
    let want = limit + 1;
    let mut out = Vec::with_capacity(want);
    let mut cursor: Option<i64> = None;
    let mut scanned = 0usize;
    loop {
        let page = store.history(&HistoryQuery { before: cursor, limit: MAX_LIMIT, ..HistoryQuery::default() })?;
        let Some(last) = page.last() else { break };
        cursor = Some(last.id);
        scanned += page.len();
        let full = page.len() == MAX_LIMIT;
        for t in page {
            if before.is_none_or(|b| t.created_ms < b) {
                out.push(t);
                if out.len() == want {
                    return Ok(out);
                }
            }
        }
        if !full || scanned >= SCAN_CAP {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: i64, ms: i64) -> ((), TxnSummary) {
        let s = TxnSummary {
            id,
            scene: "s".into(),
            kind: TxnKind::Do,
            author: "You".into(),
            author_kind: "person".into(),
            session: None,
            summary: String::new(),
            rev_before: 0,
            rev: 1,
            created_ms: ms,
            focus: None,
            undo_of: None,
            undone_by: None,
            op_count: 1,
        };
        ((), s)
    }

    #[test]
    fn time_pages_never_split_a_millisecond() {
        let mut rows = vec![t(5, 50), t(4, 40), t(3, 40), t(2, 30)];
        assert_eq!(page_by_time(&mut rows, 2), Page::Next(41));
        assert_eq!(rows.len(), 1);
        let mut rows = vec![t(5, 50), t(4, 40), t(3, 30)];
        assert_eq!(page_by_time(&mut rows, 2), Page::Next(31));
        assert_eq!(rows.len(), 2);
        let mut rows = vec![t(3, 9), t(2, 9), t(1, 9)];
        assert_eq!(page_by_time(&mut rows, 2), Page::Tie(9));
        let mut rows = vec![t(1, 9)];
        assert_eq!(page_by_time(&mut rows, 2), Page::End);
    }
}
