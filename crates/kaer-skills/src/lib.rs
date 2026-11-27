//! # kaer-skills
//!
//! Craft skills for Kaer Studio agents. A skill is a folder with a `SKILL.md`
//! (front matter `name`, `description`, optional `tags`, then markdown) plus
//! optional text files (`references/*.md`, `examples/*.json`, …).
//!
//! Skills come from three sources, highest precedence first:
//!
//! 1. **Project** — `<project dir>/skills/<name>/`
//! 2. **User** — `<config>/skills/<name>/`
//! 3. **Built-in** — the workspace `skills/` folder, embedded into the binary (read-only)
//!
//! When two sources define the same name the higher one is active and the others
//! are listed with `shadowed: true`. Enabled/disabled state is kept per name in a
//! small JSON state file. See [`SkillRegistry`].

mod frontmatter;
mod fsutil;
mod registry;

pub use frontmatter::{parse_front_matter, parse_skill_md, render_skill_md, SkillMd};
pub use registry::{
    builtin_files, SearchHit, Skill, SkillPatch, SkillProblem, SkillRegistry, SkillScope, SkillSource, SkillSummary, MAX_DESCRIPTION_CHARS,
    MAX_FILE_BYTES, MAX_IMPORT_BYTES, MAX_IMPORT_FILES,
};

use kaer_core::{KaerError, Result};

/// The file every skill folder must contain.
pub const SKILL_FILE: &str = "SKILL.md";

/// Longest allowed skill name.
pub const MAX_NAME_LEN: usize = 64;

/// Check a skill name: kebab-case `[a-z0-9-]{1,64}`, no leading, trailing or doubled `-`.
pub fn validate_name(name: &str) -> Result<()> {
    let ok_chars = name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && ok_chars
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if ok {
        return Ok(());
    }
    let suggestion = kaer_core::ids::slugify(name);
    let hint = if suggestion != name && suggestion != "node" {
        format!("names are kebab-case [a-z0-9-], 1-{MAX_NAME_LEN} chars; try \"{suggestion}\"")
    } else {
        format!("names are kebab-case [a-z0-9-], 1-{MAX_NAME_LEN} chars, e.g. \"neon-signs\"")
    };
    Err(KaerError::invalid(format!("invalid skill name {name:?}")).with_hint(hint).at("name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["a", "painting", "line-art-and-color", "x1", "2d", &"a".repeat(64)] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "A", "has space", "-a", "a-", "a--b", "a_b", "../x", "é", &"a".repeat(65)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        let e = validate_name("Neon Signs").unwrap_err();
        assert!(e.hint.unwrap().contains("neon-signs"));
    }
}
