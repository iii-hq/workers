//! Who calls decides what is written down as theirs and what they may do.

mod support;

use iii_canvas::error::codes;
use iii_canvas::functions::PERSONS;
use serde_json::{Value, json};
use support::desk;

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../iii-permissions.yaml"),
    include_str!("../../iii-permissions.yaml"),
];
/// What only the iii app or this worker itself calls.
const PLUMBING: [&str; 3] = [
    "canvas::native-ui",
    "canvas::file",
    "canvas::on-config-change",
];

fn rules(file: &str) -> impl Iterator<Item = &str> {
    let (_, rules) = file.split_once("\nrules:\n").expect("a list of rules");
    let rules = rules.lines().filter_map(|line| line.strip_prefix("  - "));
    rules.map(|rule| rule.trim().trim_matches('\''))
}

#[tokio::test]
async fn who_says_its_conversation_is_that_agent_everywhere() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    for (session, who) in [
        (json!("s-1"), "agent"),
        (json!(" "), "person"),
        (Value::Null, "person"),
    ] {
        let note = json!({ "canvas_id": canvas, "board": "cart", "words": "Larger", "session_id": session });
        let added = desk.call("canvas::notes::add", note).await;
        assert_eq!(added["note"]["by"]["who"], who, "{added}");
    }
    for function in [
        "canvas::get",
        "canvas::look",
        "canvas::check",
        "canvas::notes::list",
    ] {
        let ask = json!({ "canvas_id": canvas, "session_id": "s-1" });
        desk.call(function, ask).await;
    }
}

#[tokio::test]
async fn what_a_person_does_an_agent_is_refused() {
    let desk = desk();
    let canvas = desk.canvas().await;
    for function in PERSONS {
        // Refused before anything else of the call is read.
        let ask = json!({ "canvas_id": canvas, "session_id": "s-1" });
        let refused = desk.refused(function, ask).await;
        assert_eq!(refused.code, codes::FORBIDDEN, "{function}");
        assert!(refused.message.contains("ask them"), "{refused}");
    }
    desk.get(&canvas).await;
    assert!(desk.around.saved.lock().unwrap().is_empty());
}

/// It carries no mark when another worker makes it, or a harness that forgot.
#[tokio::test]
async fn what_is_called_in_a_turn_is_its_agents() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let call = iii_sdk::InvocationCtx {
        function_id: "canvas::delete".into(),
        invocation_id: "i-1".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: Some("iii.session.id=s-2".into()),
    };
    for (function, ask) in [
        ("canvas::delete", json!({ "canvas_id": canvas })),
        // The canvas is of s-1.
        (
            "canvas::get",
            json!({ "canvas_id": canvas, "session_id": "s-1" }),
        ),
    ] {
        let refused = iii_sdk::scope(call.clone(), desk.refused(function, ask)).await;
        assert_eq!(refused.code, codes::FORBIDDEN, "{function}");
    }
    desk.get(&canvas).await;
}

#[test]
fn the_rules_say_the_same_as_the_worker() {
    for file in RULES {
        let mut denied: Vec<&str> = rules(file)
            .filter_map(|rule| rule.strip_prefix('!'))
            .filter(|id| id.starts_with("canvas::") && !PLUMBING.contains(id))
            .collect();
        denied.sort_unstable();
        let mut persons = PERSONS.to_vec();
        persons.sort_unstable();
        assert_eq!(denied, persons);
        for id in PLUMBING {
            assert!(rules(file).any(|rule| rule.strip_prefix('!') == Some(id)));
        }
    }
}

/// A rule allows or denies. What no rule names waits for the person's yes.
#[test]
fn an_export_and_a_note_wait_for_the_person() {
    for file in RULES {
        for id in ["canvas::export", "canvas::notes::add"] {
            let decides: Vec<&str> = rules(file)
                .filter(|rule| {
                    let rule = rule.strip_prefix("function: ").unwrap_or(rule);
                    let rule = rule.trim_matches('\'').trim_start_matches('!');
                    let rule = rule.split_once('/').map_or(rule, |(_, id)| id);
                    let rule = globset::Glob::new(rule).expect("a pattern");
                    rule.compile_matcher().is_match(id)
                })
                .collect();
            assert_eq!(decides, [""; 0], "{id} would not wait for a person");
            assert!(file.contains(&format!("  # {id}: no rule")), "{id}");
        }
    }
}
