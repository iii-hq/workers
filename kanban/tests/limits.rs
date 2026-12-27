//! `kanban::project::agents`: how a new number of agents is shared among the
//! dispatch rules, and what it leaves alone in the stored configuration.

mod world;

use iii_kanban::config::normalize;
use iii_kanban::limits::{self, AgentsChange, limit_of};
use iii_kanban::store::{Board, Ticket};
use serde_json::{Value, json};
use world::boards;

fn board() -> Board {
    let now = iii_kanban::days::instant("2026-12-15T14:26:00.000Z").unwrap();
    boards::board(now)
}

/// The stored value as the configuration worker reads it to the others.
fn read(stored: &Value) -> Value {
    let text = stored.to_string().replace("${QA_ROOT}", "/srv/qa-main");
    serde_json::from_str(&text.replace("${UNSET}", "")).unwrap()
}

fn change(
    board: &Board,
    stored: &mut Value,
    project: &str,
    agents: u32,
) -> Result<AgentsChange, String> {
    limits::change(board, &read(stored), stored, project, agents)
}

/// Backend 2, frontend 1 and QA 1 on Webhooks v2, as a person wrote them.
fn stored() -> Value {
    let rule = |assignee: &str, projects: Value| json!({ "assignee": assignee, "model": "demo/model", "projects": projects });
    json!({
        "id_prefix": "KAN",
        "of_a_newer_worker": { "kept": true },
        "dispatch": [
            { "assignee": "", "note": "a rule the dispatch drops" },
            rule("backend-engineer", json!([
                { "project": "Billing migration", "root": "/srv/billing", "max_running": 2 },
                { "project": " webhooks V2 ", "root": "/srv/webhooks", "max_running": 2, "note": "mine" },
            ])),
            rule("frontend-engineer", json!([{ "project": "webhooks", "root": "/srv/webhooks-web" }])),
            rule("qa-engineer", json!([{ "project": "webhooks", "root": "${UNSET}" }, { "project": "webhooks", "root": "${QA_ROOT}", "max_running": 1 }])),
        ],
    })
}

fn shares(stored: &mut Value, agents: u32) -> (u32, u32, Vec<(String, u32, u32)>) {
    let changed = change(&board(), stored, "Webhooks v2", agents).unwrap();
    let rules = changed.rules.into_iter();
    (
        changed.from,
        changed.to,
        rules.map(|r| (r.agent, r.from, r.to)).collect(),
    )
}

#[test]
fn the_limit_is_what_the_rules_that_name_it_allow() {
    let (board, rules) = (board(), normalize(&read(&stored())).dispatch);
    assert_eq!(limit_of(&board, &rules, "webhooks"), Some(4));
    assert_eq!(limit_of(&board, &rules, "billing"), Some(2));
    assert_eq!(limit_of(&board, &rules, "docs"), None);
    assert_eq!(limit_of(&board, &[], "webhooks"), None);
}

/// The preview of the overview divides by the limit, so a number edited by hand must never make it 0.
#[test]
fn a_rule_edited_to_no_agents_still_counts_one() {
    let board = board();
    let one = |max_running: Value| {
        let mut stored = stored();
        stored["dispatch"] = json!([{ "assignee": "qa-engineer", "model": "demo/model",
            "projects": [{ "project": "webhooks", "root": "/srv/qa", "max_running": max_running }] }]);
        let limit = limit_of(&board, &normalize(&stored).dispatch, "webhooks");
        (
            limit,
            change(&board, &mut stored, "webhooks", 3).map(|change| (change.from, change.to)),
        )
    };
    assert_eq!(one(json!(0)), (Some(1), Ok((1, 3))));
    // Not a number of agents at all: the dispatch drops the rule, and there is no limit to divide by.
    for wrong in [json!(-1), json!("0"), Value::Null] {
        let (limit, changed) = one(wrong);
        assert_eq!(limit, None);
        assert!(changed.unwrap_err().contains("no dispatch rule names"));
    }
}

#[test]
fn one_more_goes_to_the_longest_queue_and_nothing_else_changes() {
    let mut value = stored();
    // In To do on Webhooks v2: backend 2 (67, 71), frontend 3 (75, 76, 79), QA none.
    let (from, to, rules) = shares(&mut value, 5);
    assert_eq!((from, to), (4, 5));
    assert_eq!(
        rules,
        [
            ("backend-engineer".into(), 2, 2),
            ("frontend-engineer".into(), 1, 2),
            ("qa-engineer".into(), 1, 1),
        ]
    );
    let mut expected = stored();
    expected["dispatch"][2]["projects"][0]["max_running"] = json!(2);
    assert_eq!(value, expected);
    assert_eq!(
        limit_of(&board(), &normalize(&read(&value)).dispatch, "webhooks"),
        Some(5)
    );

    // Each one more shortens the queue it went to.
    let (_, _, rules) = shares(&mut stored(), 9);
    let to: Vec<u32> = rules.iter().map(|rule| rule.2).collect();
    assert_eq!(to, [4, 4, 1]);
}

/// A `${VAR}` root is one the dispatch works in: its number changes, and it stays as it was written.
#[test]
fn a_root_from_the_environment_is_found_and_kept() {
    let mut value = stored();
    let qa = json!({ "assignee": "qa-engineer", "model": "demo/model", "projects": [
        { "project": "billing", "root": "${QA_ROOT}" }, { "project": "webhooks", "root": "${QA_ROOT}" }] });
    value["dispatch"] = json!([qa]);
    assert_eq!(
        shares(&mut value, 3),
        (1, 3, vec![("qa-engineer".into(), 1, 3)])
    );
    let mut expected = json!([qa]);
    expected[0]["projects"][1]["max_running"] = json!(3);
    assert_eq!(value["dispatch"], expected);
}

/// Someone saves another configuration while it is read: the places in one are not the places in the other.
#[tokio::test]
async fn the_configuration_is_read_twice_from_one_moment() {
    let old = json!({ "root": "${QA_ROOT}" });
    let new = json!({ "project": "docs", "root": "${QA_ROOT}" });
    let reads = async |moments: &[&Value]| {
        let next = std::cell::Cell::new(0);
        let answer = limits::read_both(|raw| {
            let now = moments[next.get().min(moments.len() - 1)];
            next.set(next.get() + 1);
            std::future::ready(Ok(if raw { now.clone() } else { read(now) }))
        });
        (answer.await, next.get())
    };
    let (found, asked) = reads(&[&old]).await;
    assert_eq!((found.unwrap(), asked), ((read(&old), old.clone()), 3));
    // Before or after the one in the middle.
    for moments in [&[&old, &new][..], &[&old, &old, &new]] {
        let (found, asked) = reads(moments).await;
        assert_eq!((found.unwrap(), asked), ((read(&new), new.clone()), 5));
    }
    let always = [&old, &old, &new, &new, &old, &old, &new];
    let error = reads(&always).await.0.unwrap_err().to_string();
    assert!(error.contains("nothing was written"), "{error}");
}

/// The dispatch gives a card to the first rule that wants it, also when that one has no room.
#[test]
fn a_rule_that_never_gets_a_card_adds_no_agents() {
    let board = board();
    let rule = |assignee: &str, extra: Value| {
        let mut rule = json!({ "assignee": assignee, "model": "demo/model",
            "projects": [{ "project": "webhooks", "root": "/srv/webhooks" }] });
        rule.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        rule
    };
    let limit = |rules: Value| {
        limit_of(
            &board,
            &normalize(&json!({ "dispatch": rules })).dispatch,
            "webhooks",
        )
    };
    let plain = json!({});
    let twice = json!([
        rule("qa-engineer", plain.clone()),
        rule("qa-engineer", plain.clone())
    ]);
    assert_eq!(limit(twice.clone()), Some(1));
    // The second one takes the cards of an actor the first doesn't.
    let actors = json!({ "actors": ["user", "tech-lead"] });
    assert_eq!(
        limit(json!([
            rule("qa-engineer", plain.clone()),
            rule("qa-engineer", actors.clone())
        ])),
        Some(2)
    );
    assert_eq!(
        limit(json!([
            rule("qa-engineer", actors),
            rule("qa-engineer", plain.clone())
        ])),
        Some(1)
    );
    // The first one also takes what is its agent's.
    let agent = json!({ "agent": "qa-engineer" });
    assert_eq!(
        limit(json!([
            rule("backend-engineer", agent.clone()),
            rule("qa-engineer", plain.clone())
        ])),
        Some(1)
    );
    assert_eq!(
        limit(json!([
            rule("qa-engineer", plain),
            rule("backend-engineer", agent)
        ])),
        Some(2)
    );
    let mut value = json!({ "dispatch": twice });
    assert_eq!(
        shares(&mut value, 4),
        (1, 4, vec![("qa-engineer".into(), 1, 4)])
    );
    assert_eq!(value["dispatch"][0]["projects"][0]["max_running"], 4);
    assert_eq!(value["dispatch"][1], twice[1]);
}

/// A card in Backlog waits for nobody, and one an agent moved to To do is not the dispatch's.
#[test]
fn only_the_cards_a_rule_would_start_are_its_queue() {
    let not_started: [fn(&mut Ticket); 2] = [
        |ticket| ticket.status = "backlog".into(),
        |ticket| {
            ticket.created_by = "tech-lead".into();
            ticket.activity.clear();
        },
    ];
    for put_aside in not_started {
        let mut board = board();
        for ticket in board.tickets.values_mut() {
            if ticket.assignee.as_deref() == Some("frontend-engineer") && ticket.status == "todo" {
                put_aside(ticket);
            }
        }
        let changed = change(&board, &mut stored(), "webhooks", 5).unwrap();
        let to: Vec<u32> = changed.rules.iter().map(|rule| rule.to).collect();
        assert_eq!(to, [3, 1, 1]);
    }
}

#[test]
fn one_less_comes_from_the_fewest_running_and_each_keeps_one() {
    let mut value = stored();
    assert_eq!(shares(&mut value, 9).1, 9);
    // Running: one each. The one that may have the most gives first.
    let to: Vec<u32> = shares(&mut value, 4).2.iter().map(|rule| rule.2).collect();
    assert_eq!(to, [1, 2, 1]);
    let to: Vec<u32> = shares(&mut value, 3).2.iter().map(|rule| rule.2).collect();
    assert_eq!(to, [1, 1, 1]);
    let before = value.clone();
    assert_eq!(shares(&mut value, 3).0, 3);
    assert_eq!(value, before, "asking for what it has writes nothing");
}

#[test]
fn a_refusal_says_what_to_do() {
    let refused = |mut value: Value, project: &str, agents: u32| {
        let before = value.clone();
        let error = change(&board(), &mut value, project, agents).unwrap_err();
        assert_eq!(value, before);
        error
    };
    for (project, agents, says) in [
        ("Nowhere", 3, "kanban::project::list"),
        ("Docs site", 3, "`dispatch`"),
        (
            "Webhooks v2",
            2,
            "3 dispatch rules name project Webhooks v2",
        ),
        ("Webhooks v2", 100, "from 3 to 99"),
        ("Billing migration", 0, "from 1 to 99"),
    ] {
        let error = refused(stored(), project, agents);
        assert!(error.contains(says), "{error}");
    }
    // Nothing stored yet.
    assert!(refused(Value::Null, "Webhooks v2", 3).contains("`dispatch`"));
    let mut put_away = board();
    put_away.projects.get_mut("webhooks").unwrap().archived_at =
        Some("2026-12-15T10:00:00.000Z".into());
    let error = change(&put_away, &mut stored(), "webhooks", 5).unwrap_err();
    assert!(error.contains("archived"), "{error}");
}
