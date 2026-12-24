//! What the skill tells an agent to call is there, and takes what it shows.

mod support;

use iii_canvas::functions::catalog;
use serde_json::{Value, json};
use support::keeps;

const SKILL: &str = include_str!("../skills/SKILL.md");
const CRAFT: &str = include_str!("../skills/craft.md");
const README: &str = include_str!("../README.md");

/// Each `canvas::…` that a payload follows, with it.
fn shown(text: &str) -> Vec<(String, Value)> {
    let mut calls = Vec::new();
    for (at, _) in text.match_indices("canvas::") {
        let rest = &text[at..];
        let named = |c: char| c.is_ascii_lowercase() || c == ':' || c == '-';
        let end = rest.find(|c| !named(c)).unwrap_or(rest.len());
        let (id, after) = rest.split_at(end);
        let after = after.trim_start_matches([' ', '`']);
        if !after.starts_with('{') {
            continue;
        }
        let payload = serde_json::Deserializer::from_str(after).into_iter().next();
        match payload {
            Some(Ok(payload)) => calls.push((id.to_string(), payload)),
            // `iii call canvas::look --json '{…}'` and the like.
            _ => assert!(after.starts_with("{…}"), "{id} is shown with no JSON"),
        }
    }
    calls
}

#[test]
fn the_calls_in_the_skill_pass_their_schemas() {
    let catalog = catalog();
    let mut seen = Vec::new();
    for (id, payload) in [SKILL, CRAFT, README].into_iter().flat_map(shown) {
        let spec = catalog.iter().find(|spec| spec.function_id == id);
        let spec = spec.unwrap_or_else(|| panic!("nobody serves {id}"));
        let schema = json!(spec.request_schema);
        keeps(&schema, &schema, &payload).unwrap_or_else(|why| panic!("{id} {payload}: {why}"));
        seen.push(id);
    }
    for id in [
        "canvas::create",
        "canvas::plan",
        "canvas::board::write",
        "canvas::board::edit",
        "canvas::look",
        "canvas::notes::answer",
        "canvas::rounds::start",
        "canvas::rounds::finish",
    ] {
        assert!(seen.iter().any(|shown| shown == id), "{id} isn't shown");
    }
}

/// A word that was renamed in a schema and not in the skill costs every agent a
/// call.
#[test]
fn the_functions_and_fields_the_skill_names_are_there() {
    let catalog = catalog();
    let known = json!(
        catalog
            .iter()
            .map(|spec| json!([spec.request_schema, spec.response_schema]))
            .collect::<Vec<_>>()
    )
    .to_string();
    // Beside the ones of this worker: `input`s of others, and words of CSS.
    let others = ["file://", "href", "body", "viewport"];
    for text in [SKILL, CRAFT] {
        for quoted in text.split('`').skip(1).step_by(2) {
            let word = quoted.trim();
            if let Some(name) = word.strip_prefix("canvas::") {
                let id = format!("canvas::{}", name.split(' ').next().unwrap());
                let event = ["canvas::on-notes", "canvas::on-change"].contains(&id.as_str());
                let served = catalog.iter().any(|spec| spec.function_id == id);
                assert!(event || served, "nobody serves {id}");
            }
            let field = word.len() > 1 && word.bytes().all(|c| c.is_ascii_lowercase() || c == b'_');
            if field && word.contains('_') && !others.contains(&word) {
                let named = format!("\"{word}\"");
                assert!(known.contains(&named), "no function has a {word}");
            }
        }
    }
    // A screen is named by `board`, never by an id.
    let boards = SKILL.split("canvas::create").nth(1).unwrap();
    assert!(boards.contains("each with its `board`"), "{boards}");
}
