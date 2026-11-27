mod common;

use kaer_core::error::ErrorCode;
use kaer_engine::catalog::tool;
use kaer_engine::guide::{guide, topics, TOPICS};

#[test]
fn every_topic_renders_at_a_readable_length() {
    assert_eq!(topics(), &TOPICS[..]);
    assert_eq!(TOPICS.len(), 13);
    for t in TOPICS {
        let text = guide(Some(t)).unwrap_or_else(|e| panic!("{t}: {}", e.to_line()));
        let lines = text.lines().count();
        assert!((40..=150).contains(&lines), "guide {t} has {lines} lines");
        assert!(text.starts_with("# "), "guide {t} starts with a title");
    }
    assert_eq!(guide(None).unwrap(), guide(Some("overview")).unwrap());
    assert_eq!(guide(Some(" Camera ")).unwrap(), guide(Some("camera")).unwrap());
}

#[test]
fn every_json_example_parses_and_tool_examples_validate() {
    let mut tool_examples = 0;
    for t in TOPICS {
        let text = guide(Some(t)).unwrap();
        for (_, info, body) in common::fences(&text) {
            let mut words = info.split_whitespace();
            if words.next() != Some("json") {
                continue;
            }
            let values = common::json_values(&body).unwrap_or_else(|e| panic!("guide {t}: bad JSON ({e}):\n{body}"));
            assert!(!values.is_empty(), "guide {t}: empty json block");
            let Some(name) = words.next() else { continue };
            let def = tool(name).unwrap_or_else(|| panic!("guide {t}: fence names unknown tool {name}"));
            for v in values {
                if let Err(e) = def.check(&v) {
                    panic!("guide {t}: {name} example fails the schema: {}\n{v}", e.to_line());
                }
                if let Err(e) = common::mini_validate(&def.input_schema, &v, name) {
                    panic!("guide {t}: {name} example fails the mini validator: {e}\n{v}");
                }
                tool_examples += 1;
            }
        }
    }
    assert!(tool_examples >= 40, "only {tool_examples} tool examples in the guide");
}

#[test]
fn unknown_topic_lists_topics() {
    let e = guide(Some("animaton")).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("topic"));
    let hint = e.hint.unwrap();
    assert!(hint.contains("\"animation\""), "{hint}");
    assert!(TOPICS.iter().all(|t| hint.contains(t)), "{hint}");
}

/// Every `skills` example in the guide runs against the built-in skills.
#[test]
fn skills_examples_run_against_the_builtins() {
    let (_d, e) = common::engine();
    let agent = e.open_session("claude-code", kaer_engine::CallerKind::Agent, None);
    let mut ran = 0;
    for t in TOPICS {
        let text = guide(Some(t)).unwrap();
        for (_, info, body) in common::fences(&text) {
            if info.split_whitespace().collect::<Vec<_>>() != ["json", "skills"] {
                continue;
            }
            for v in common::json_values(&body).unwrap() {
                let out = e.call_blocking(&agent, "skills", v.clone());
                assert!(!out.is_error(), "guide {t}: skills {v} fails: {}", out.text);
                ran += 1;
            }
        }
    }
    assert!(ran >= 4, "only {ran} skills examples");
}
