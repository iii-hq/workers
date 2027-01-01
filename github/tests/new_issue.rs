//! From what a repository asks for to an issue that is filed, and closed as
//! one that was there already.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/day.rs"]
mod day;
use day::{Day, on};

const FORM: &str = "name: Bug\ndescription: Something is wrong\nlabels: [bug]\nbody:\n  - type: input\n    attributes: { label: Version }\n    validations: { required: true }\n";
const IDEA: &str = "---\nname: Idea\nabout: Something new\nlabels: enhancement\n---\n## Why\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repository_says_what_it_wants_in_an_issue() {
    let day = Day::new().await;
    let ask = |more: Value| {
        let mut call = json!({ "repo": "acme/shop" });
        call["fresh"] = more;
        call
    };
    let none = day.call("github::repo::templates", ask(json!(false))).await;
    assert_eq!(
        (&none["issues"], &none["pulls"], &none["blank"]),
        (&json!([]), &json!([]), &json!(true))
    );
    day.change_state(|state| {
        let github = json!({ "description": "", "private": false, "pushed": "2026-12-01T00:00:00Z", "milestones": [] });
        state["repos"][".github"] = github;
        state["code"] = json!({ ".github": { ".github/ISSUE_TEMPLATE/idea.md": IDEA } });
    });
    // A read asked to be fresh waits two seconds after another one.
    let wait = || tokio::time::sleep(std::time::Duration::from_millis(2100));
    wait().await;
    let owners = day.call("github::repo::templates", ask(json!(true))).await;
    assert_eq!(owners["issues"][0]["name"], "Idea");
    assert_eq!(owners["issues"][0]["body"], "## Why\n");
    day.change_state(|state| {
        state["code"]["shop"] = json!({
            ".github/ISSUE_TEMPLATE/bug.yml": FORM,
            ".github/ISSUE_TEMPLATE/old.md": "No name",
            ".github/pull_request_template.md": "## What changes",
        });
    });
    wait().await;
    let own = day.call("github::repo::templates", ask(json!(true))).await;
    assert_eq!(own["issues"].as_array().unwrap().len(), 1);
    let field = json!({ "kind": "input", "label": "Version", "required": true });
    assert_eq!(own["issues"][0]["fields"], json!([field]));
    assert_eq!(own["broken"][0]["file"], "old.md");
    assert_eq!(own["pulls"][0]["body"], "## What changes");

    assert_eq!((&own["blank"], &own["links"]), (&json!(true), &json!([])));
    day.change_state(|state| {
        state["repos"]["shop"]["blank"] = json!(false);
        state["repos"]["shop"]["links"] = json!([
            { "name": "Help", "about": "Ask us", "url": "https://acme.example/help" },
            { "name": "Odd", "about": "Do not", "url": "javascript:alert(1)" },
        ]);
    });
    wait().await;
    let own = day.call("github::repo::templates", ask(json!(true))).await;
    let help = json!({ "name": "Help", "about": "Ask us", "url": "https://acme.example/help" });
    assert_eq!(
        (&own["blank"], &own["links"]),
        (&json!(false), &json!([help]))
    );
    assert_eq!(own["broken"][1]["file"], "config.yml");

    let gone = json!({ "repo": "acme/gone" });
    let (code, _) = day.refused("github::repo::templates", gone).await;
    assert_eq!(code, "not_found");
    // What the login may not read is no repository without templates.
    day.change_state(|state| {
        let said = "Resource not accessible by personal access token";
        state["withheld"] = json!({ "repository": ["FORBIDDEN", said] });
    });
    let docs = json!({ "repo": "acme/docs" });
    let (code, _) = day.refused("github::repo::templates", docs).await;
    assert_eq!(code, "forbidden");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_issue_begins_in_its_milestone_and_ends_as_a_duplicate() {
    let day = Day::new().await;
    let new = |milestone: &str| json!({ "repo": "acme/shop", "title": "Again", "body": "### Version\n\n2", "milestone": milestone });
    let (_, words) = day.refused("github::issue::create", new("May")).await;
    assert!(words.contains("'May' not found"), "{words}");
    let done = day.call("github::issue::create", new("January")).await;
    let url = done["output"].as_str().unwrap();
    let number: u64 = url.rsplit('/').next().unwrap().parse().unwrap();
    assert_eq!(day.item(number).await["milestone"]["title"], "January");

    let close = |reason: &str| on(number, json!({ "reason": reason, "duplicate_of": 484 }));
    let (_, words) = day
        .refused("github::issue::close", close("completed"))
        .await;
    assert!(words.contains("--reason duplicate"), "{words}");
    day.call("github::issue::close", close("duplicate")).await;
    let card = &day.item(number).await["card"];
    assert_eq!(
        (&card["state"], &card["state_reason"]),
        (&json!("CLOSED"), &json!("DUPLICATE"))
    );
}
