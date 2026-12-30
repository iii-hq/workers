//! What an agent may call, decided once: every function of the worker is in `PERSONS` or in `AGENTS`, and whoever else
//! keeps a list (both policy files, `fp`, `code-runner`) says the same. A new function without a decision fails here.

mod support;

use iii_cloud::functions::catalog;
use iii_cloud::handoff::{LATER, function_policy};
use iii_cloud::power::{AGENTS, Caller, PERSONS, persons_call};
use iii_cloud::types::Intent;
use serde_json::Value;

const FILES: [&str; 2] = ["iii-permissions.yaml", "../iii-permissions.yaml"];

/// The one an agent calls with the person's OK at each call: it pushes, and opens a pull request, in their name.
const ASKED: &str = "iii-cloud::handoff::push";

fn text(path: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// The rules of a policy file, in order.
fn rules(path: &str) -> Vec<String> {
    let policy: Value = serde_yaml_ng::from_str(&text(path)).unwrap();
    let rules = policy["rules"].as_array().unwrap();
    rules
        .iter()
        .filter_map(|r| r.as_str().map(str::to_owned))
        .filter(|r| r.contains("iii-cloud::"))
        .collect()
}

/// First match wins.
fn allowed(rules: &[String], id: &str) -> bool {
    let rule = rules.iter().find(|r| {
        let r = r.trim_start_matches('!');
        r == id
            || r.strip_suffix('*')
                .is_some_and(|start| id.starts_with(start))
    });
    rule.is_some_and(|r| !r.starts_with('!'))
}

/// The guide has the agent open the page beside the chat and offer its copy as the chat's folder. Both only show the
/// person something, and the second has a card of its own that asks them.
#[test]
fn showing_the_person_a_page_or_the_folder_card_asks_for_no_ok_first() {
    let policy: Value = serde_yaml_ng::from_str(&text("../iii-permissions.yaml")).unwrap();
    let rules: Vec<String> = (policy["rules"].as_array().unwrap().iter())
        .filter_map(|r| r.as_str().map(str::to_owned))
        .collect();
    let guide = text("skills/onboarding.md");
    for id in ["ade::workspace::open", "ade::working-directory::propose"] {
        assert!(guide.contains(id), "{id} left the guide");
        assert!(allowed(&rules, id), "{id} asks for an OK");
    }
}

/// Every id the worker's source registers, the ones `catalog` leaves out too.
fn registered() -> Vec<String> {
    let mut ids: Vec<String> = catalog().iter().map(|s| s.function_id.into()).collect();
    // `iii-console-ui` registers this one, by the worker's name (src/ui.rs).
    ids.push("iii-cloud::ui-content".into());
    // And `iii-native-ui` this one (src/native_ui.rs).
    ids.push("iii-cloud::native-ui".into());
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut dirs = vec![src];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            // `const SOME_ID: &str = "iii-cloud::…"`: how the source names every function it registers.
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let id = line
                    .split_once("const ")
                    .and_then(|(_, rest)| rest.split_once(": &str = \"iii-cloud::"))
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .map(|(id, _)| format!("iii-cloud::{id}"));
                ids.extend(id.filter(|id| !ids.contains(id)));
            }
        }
    }
    ids
}

#[test]
fn every_function_is_the_persons_or_an_agents_and_never_neither() {
    let ids = registered();
    assert!(ids.iter().any(|id| id == "iii-cloud::on-config-change"));
    for id in &ids {
        let id = id.as_str();
        let (person, agent) = (PERSONS.contains(&id), AGENTS.contains(&id));
        assert!(
            person != agent,
            "{id}: decide who may call it, in PERSONS or in AGENTS (src/power.rs), then in both iii-permissions.yaml"
        );
    }
    // A name nothing registers is a decision about nothing.
    for id in PERSONS.iter().chain(&AGENTS) {
        assert!(ids.iter().any(|x| x == id), "{id} is registered");
    }
}

#[test]
fn both_policy_files_say_the_same() {
    for file in FILES {
        let rules = rules(file);
        for id in PERSONS {
            assert!(!allowed(&rules, id), "{file} lets an agent call {id}");
        }
        for id in AGENTS.iter().filter(|id| **id != ASKED) {
            assert!(allowed(&rules, id), "{file} keeps an agent from {id}");
        }
        // Neither allowed nor denied: a rule of either kind, a glob too, would decide in the person's place.
        let named = |r: &&String| {
            let r = r.trim_start_matches('!');
            r == ASKED || r.strip_suffix('*').is_some_and(|s| ASKED.starts_with(s))
        };
        assert_eq!(rules.iter().find(named), None, "{file}: {ASKED}");
    }
}

#[test]
fn a_turn_the_worker_starts_is_denied_what_is_the_persons() {
    for intent in [Intent::Fix, Intent::Ask, Intent::Investigate] {
        let policy = function_policy(intent);
        let has = |list: &str, id: &str| {
            let list = policy[list].as_array().unwrap();
            list.iter().any(|x| x == id)
        };
        for id in PERSONS {
            assert!(has("deny", id), "{intent:?}: {id}");
            assert!(!has("allow", id), "{intent:?}: {id}");
        }
    }
    // One that looks only reads: nothing that acts is in its list.
    let policy = function_policy(Intent::Investigate);
    let allow = policy["allow"].as_array().unwrap();
    assert!(allow.iter().all(|x| {
        let id = x.as_str().unwrap();
        id != "*" && !id.starts_with("iii-cloud::auto::") && id != "iii-cloud::check"
    }));
}

/// An agent's own, which no worker may call for it: what tells whose turn it is stays behind.
const BY_ITSELF: [&str; 1] = ["iii-cloud::publish"];

/// `fp` and `code-runner` call with their own authority: what they refuse is the same list.
#[test]
fn the_workers_that_call_for_an_agent_refuse_the_same() {
    for (file, events) in [
        ("../fp/src/pipe.rs", true),
        ("../code-runner/src/agent_dispatch.rs", false),
    ] {
        let source = text(file);
        for id in PERSONS {
            // A guest's code may observe an event, and that check is the same there.
            if events || !id.contains("::on-") {
                assert!(source.contains(&format!("\"{id}\"")), "{file}: {id}");
            }
        }
        for id in AGENTS {
            let refused = source.contains(&format!("\"{id}\""));
            assert_eq!(refused, BY_ITSELF.contains(&id), "{file}: {id}");
        }
    }
}

/// A hand-off's own chat has nothing called later: the mark would be gone, and with it what it may do here. Other chats
/// are not this worker's to say, and it refuses what comes to it that way (`tests/who_engine.rs`).
#[test]
fn the_chat_of_a_hand_off_has_nothing_called_later() {
    let policy = function_policy(Intent::Fix);
    let deny = policy["deny"].as_array().unwrap();
    for id in LATER {
        assert!(deny.iter().any(|x| x == id), "a turn: {id}");
    }
    // The queue has each under two names.
    let queue = std::fs::read_to_string("../queue/src/functions.rs").unwrap();
    for own in [
        "publish",
        "redrive",
        "redrive-message",
        "redrive-messages",
        "replace",
    ] {
        let id = format!("queue::{own}");
        assert!(
            queue.contains(&format!("\"{id}\"")),
            "the queue has no {id}"
        );
        assert!(LATER.contains(&id.as_str()), "{id}");
    }
}

#[tokio::test]
async fn the_worker_refuses_an_agent_what_nobody_decided() {
    let h = support::harness("http://127.0.0.1:9", std::sync::Arc::default());
    let agent = Caller::Agent(Some("a-chat".into()));
    let less = ["iii-cloud::handoff::stop", "iii-cloud::handoff::reach"];
    for id in PERSONS
        .iter()
        .filter(|id| !less.contains(id))
        .chain(&["iii-cloud::added::tomorrow"])
    {
        let e = persons_call(&h.ctx, id, &agent).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY");
        persons_call(&h.ctx, id, &Caller::Other(None))
            .await
            .unwrap();
    }
    for id in AGENTS {
        persons_call(&h.ctx, id, &agent).await.unwrap();
    }
}

#[test]
fn what_says_agents_never_call_it_is_the_persons() {
    for spec in catalog() {
        if spec.description.contains("Agents never call it") {
            assert!(PERSONS.contains(&spec.function_id), "{}", spec.function_id);
        }
    }
}

/// Approvals can be off, and then nobody reads the policy: the turn's own list is what stops it.
#[test]
fn a_fix_turn_is_denied_all_that_the_policy_denies() {
    let policy = iii_cloud::handoff::function_policy(iii_cloud::types::Intent::Fix);
    let deny = policy["deny"].as_array().unwrap();
    for file in ["iii-permissions.yaml", "../iii-permissions.yaml"] {
        let rules = rules(file);
        let denied: Vec<&str> = rules.iter().filter_map(|r| r.strip_prefix('!')).collect();
        assert!(denied.len() >= 30, "{file}: {denied:?}");
        for id in denied {
            assert!(deny.contains(&Value::from(id)), "{file}: {id}");
        }
    }
}
