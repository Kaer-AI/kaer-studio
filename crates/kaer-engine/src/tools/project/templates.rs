//! Project templates: the scenes a new project starts with.

use kaer_core::edit::{apply_edits, parse_edit};
use kaer_core::model::{ProjectSettings, Scene, SceneKind};
use kaer_core::{KaerError, Result};
use serde_json::json;

/// What `project create` starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Template {
    /// One still, "canvas".
    Blank,
    /// One 2048×1536 still "painting" with a paint layer "Paint 1" (id `paint`) on top.
    Painting,
    /// A "character-sheet" still plus three empty 3 s shots.
    Anime,
    /// Six empty 2 s shots.
    Storyboard,
}

/// Template names, in catalog order.
pub(crate) const NAMES: &[&str] = &["blank", "painting", "anime", "storyboard"];

impl Template {
    /// Parse a template name (case-insensitive) with a did-you-mean hint.
    pub(crate) fn parse(s: &str) -> Result<Template> {
        match s.trim().to_ascii_lowercase().as_str() {
            "blank" | "" => Ok(Template::Blank),
            "painting" => Ok(Template::Painting),
            "anime" => Ok(Template::Anime),
            "storyboard" => Ok(Template::Storyboard),
            other => Err(kaer_core::props::unknown("template", other, NAMES)),
        }
    }

    /// The stable name (`anime`).
    pub(crate) fn name(self) -> &'static str {
        match self {
            Template::Blank => "blank",
            Template::Painting => "painting",
            Template::Anime => "anime",
            Template::Storyboard => "storyboard",
        }
    }

    /// Frame size when the caller gives none.
    pub(crate) fn default_size(self) -> (u32, u32) {
        match self {
            Template::Painting => (2048, 1536),
            _ => (1920, 1080),
        }
    }

    /// The template's scenes for these settings, in storyboard order (`order`
    /// 0..n, rev 0).
    pub(crate) fn scenes(self, s: &ProjectSettings) -> Result<Vec<Scene>> {
        let fps = s.fps.max(1);
        let mut out = match self {
            Template::Blank => vec![still("canvas", "Canvas", s)],
            Template::Painting => {
                let mut sc = still("painting", "Painting", s);
                add_paint_layer(&mut sc)?;
                vec![sc]
            }
            Template::Anime => {
                let mut v = vec![still("character-sheet", "Character sheet", s)];
                v.extend((1..=3).map(|i| shot(i, fps * 3, s)));
                v
            }
            Template::Storyboard => (1..=6).map(|i| shot(i, fps * 2, s)).collect(),
        };
        for (i, sc) in out.iter_mut().enumerate() {
            sc.order = i as i64;
        }
        Ok(out)
    }
}

fn still(id: &str, name: &str, s: &ProjectSettings) -> Scene {
    let mut sc = Scene::new(id, name, SceneKind::Still, s.width, s.height, s.fps.max(1));
    sc.background = s.background.clone();
    sc
}

fn shot(n: u32, duration: u32, s: &ProjectSettings) -> Scene {
    let mut sc = Scene::new(format!("shot-{n:02}"), format!("Shot {n}"), SceneKind::Shot, s.width, s.height, s.fps.max(1));
    sc.background = s.background.clone();
    sc.duration = duration.max(1);
    sc
}

/// One paint layer "Paint 1" (id `paint`) at scene size on top (kaer-core paint defaults).
fn add_paint_layer(scene: &mut Scene) -> Result<()> {
    let op = parse_edit(&json!({ "op": "create", "node": { "type": "paint", "id": "paint", "name": "Paint 1" } }))?;
    apply_edits(scene, &[op]).map_err(|e| KaerError::internal(format!("painting template: {}", e.message)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_core::model::NodeKind;

    #[test]
    fn templates_build() {
        let s = ProjectSettings { width: 2048, height: 1536, fps: 24, background: Some("#ffffff".into()) };
        let p = Template::Painting.scenes(&s).unwrap();
        assert_eq!(p.len(), 1);
        let NodeKind::Paint { w, h, cels, .. } = &p[0].nodes["paint"].kind else { panic!("paint layer") };
        assert_eq!((*w, *h, cels.len()), (2048, 1536, 1));
        assert_eq!(p[0].nodes["paint"].name, "Paint 1");
        let a = Template::Anime.scenes(&ProjectSettings::default()).unwrap();
        let ids: Vec<&str> = a.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["character-sheet", "shot-01", "shot-02", "shot-03"]);
        assert_eq!(a[1].duration, 72);
        assert_eq!(a[3].order, 3);
        let sb = Template::Storyboard.scenes(&ProjectSettings { fps: 12, ..ProjectSettings::default() }).unwrap();
        assert_eq!((sb.len(), sb[5].id.as_str(), sb[0].duration), (6, "shot-06", 24));
        assert!(Template::parse("animee").unwrap_err().hint.unwrap().contains("anime"));
    }
}
