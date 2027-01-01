//! The world of the approved boards: five made-up projects on a Tuesday at
//! 14:26, with what waits for the person and who works. Everything is dated from
//! `now`, so the same world can be a fixture or a demo of today.
#![allow(dead_code)]

use chrono::{DateTime, Duration, NaiveTime, Utc};
use iii_kanban::config::KanbanConfig;
use iii_kanban::store::{Board, Plan};
use serde_json::{Map, Value, json};

const AGENTS: [(&str, &str); 5] = [
    ("you", "user"),
    ("be", "backend-engineer"),
    ("fe", "frontend-engineer"),
    ("qa", "qa-engineer"),
    ("pm", "product-manager"),
];

/// number, title, column, milestones, who, days since it moved; `!` before the title: high priority.
type Row = (
    u32,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    i64,
);

#[rustfmt::skip]
const WEBHOOKS: [Row; 44] = [
    (58, "!Sign webhook payloads with HMAC-SHA256", "in_review", "sp,sa", "be", 0),
    (61, "Show the retry budget of each endpoint", "in_review", "ga", "fe", 0),
    (69, "Delivery log shows the wrong time zone", "in_review", "", "qa", 0),
    (62, "!Rotate signing keys without downtime", "in_progress", "sp,sa", "be", 0),
    (64, "Verify signatures in the Node SDK", "in_progress", "sp", "fe", 0),
    (66, "Document the signature header", "in_progress", "sp", "pm", 0),
    (70, "!Attack the delivery endpoint from outside", "in_progress", "sa", "qa", 0),
    (72, "Choose the audit firm", "todo", "sa", "you", 3),
    (67, "Refuse a payload older than 5 minutes", "todo", "sp", "be", 1),
    (71, "Keep a record of who read a signing key", "todo", "sa", "be", 1),
    (73, "Fix what the audit finds", "todo", "sa", "", 4),
    (75, "Delivery chart for the last 30 days", "todo", "ga", "fe", 2),
    (76, "Filter deliveries by status", "todo", "ga", "fe", 6),
    (79, "What an endpoint with no deliveries shows", "todo", "ga", "fe", 2),
    (78, "Support Ed25519 signatures", "backlog", "", "", 8),
    (80, "Export deliveries as CSV", "backlog", "ga", "", 7),
    (81, "Show the payload beside its signature", "backlog", "ga", "", 7),
    (82, "Invite a teammate to one endpoint", "backlog", "ga", "", 9),
    (83, "Keyboard shortcuts in the delivery log", "backlog", "ga", "", 9),
    (84, "Announce the dashboard", "backlog", "ga", "", 9),
    (56, "Limit the tries to read a signing key", "done", "sa", "be", 1),
    (55, "Refuse a key shorter than 32 bytes", "done", "sp", "be", 4),
    (51, "Show the signing key only once", "done", "sp", "fe", 5),
    (52, "Compare signatures in constant time", "done", "sp,sa", "be", 6),
    (50, "Take payloads out of the error logs", "done", "sa", "be", 6),
    (48, "Add the timestamp to the signature", "done", "sp", "be", 7),
    (49, "List every place a payload is stored", "done", "sa", "qa", 11),
    (47, "Sign the raw body, not the parsed one", "done", "sp", "be", 12),
    (46, "Store signing keys encrypted", "done", "sp", "be", 13),
    (45, "Create a signing key per endpoint", "done", "sp", "be", 13),
    (44, "Write down the retry policy", "done", "rp", "pm", 14),
    (43, "Load test: 10,000 retries at once", "done", "rp", "qa", 18),
    (42, "A timeout counts as a failed try", "done", "rp", "be", 19),
    (41, "Count the retries of each endpoint", "done", "rp", "fe", 20),
    (40, "Replay the dead letters of one endpoint", "done", "rp", "be", 20),
    (39, "Dead letters keep the whole payload", "done", "rp", "be", 21),
    (38, "E-mail the owner of a paused endpoint", "done", "rp", "fe", 21),
    (37, "Pause an endpoint that keeps failing", "done", "rp", "be", 25),
    (36, "Retry by hand from the delivery log", "done", "rp", "fe", 26),
    (35, "A random pause between retries", "done", "rp", "be", 27),
    (34, "Keep the order of deliveries", "done", "rp", "be", 28),
    (33, "Stop at 410 Gone", "done", "rp", "be", 32),
    (32, "Stop retrying after 24 hours", "done", "rp", "be", 33),
    (31, "Retry a failed delivery with backoff", "done", "rp", "be", 34),
];

/// A milestone: id, name, the day it starts, is due and was completed, from today.
type Step = (&'static str, &'static str, i64, i64, Option<i64>);

/// A project of the background: its first ticket's number, its milestones with
/// their tickets in order, and how many days ago each of the first ones was done.
struct Side {
    id: &'static str,
    name: &'static str,
    color: Option<&'static str>,
    start: i64,
    first: u32,
    steps: &'static [Step],
    titles: &'static [&'static str],
    done: &'static [i64],
    who: &'static [&'static str],
    /// Days since anything in it changed.
    still: i64,
}

#[rustfmt::skip]
const SIDES: [Side; 4] = [
    Side {
        id: "billing", name: "Billing migration", color: Some("purple"), start: -29, first: 85, still: 0, who: &["be", "qa"],
        steps: &[("wb", "Write to both", -29, -10, Some(-8)), ("rb", "Read from both", -7, 8, None), ("so", "Switch over", 9, 28, None), ("cu", "Clean up", 29, 38, None)],
        titles: &[
            "Map every table to the new one|Copy the customers|Copy the invoices|Copy the payment methods|Write invoices to both|Write refunds to both|Write credits to both|Count the rows of both each night|Tell when the two differ|Repair a row that differs|Keep the old identifiers|Try a write that fails halfway|Measure what two writes cost",
            "Read customers from the new one|Compare each answer with the old one|Read invoices from the new one|Read payment methods from the new one|Round amounts the same way|Read taxes from the new one|Choose where reads come from|Read refunds from the new one|Read credits from the new one|Read the monthly report from the new one|Go back to the old one with one switch|Load test the new one|Show the finance team the differences|Read coupons from the new one|Read trials from the new one|Answer in less than 100 ms",
            "Agree on the day with support|Stop writing to the old one|Move the webhooks of payments|Move the export for accounting|Move the public API|Move the admin pages|Watch the first invoices of the month|Retry the payments of the day|Tell customers what changes|Write down how to go back|Rehearse it on a copy|Move the refunds page|Move the tax reports|Check one month against the bank",
            "Delete the double writes|Delete the comparison|Archive the old tables|Delete the switch|Close the old database|Remove the old client|Write down what was learned",
        ],
        done: &[27, 26, 25, 24, 21, 19, 18, 16, 13, 11, 10, 9, 8, 6, 5, 4, 3, 2, 1],
    },
    Side {
        id: "mobile", name: "Mobile onboarding", color: Some("teal"), start: -33, first: 135, still: 0, who: &["fe"],
        steps: &[("fr", "First run", -33, -17, Some(-17)), ("ac", "Accounts", -17, -3, Some(-3)), ("ld", "Last details", -4, 8, None)],
        titles: &[
            "Welcome screen|Ask for notifications later, not first|Choose a language|Draw the empty home|Explain the first step in one line|Skip what can wait|Remember where the person stopped|Open from an invite link|Light and dark|Large text|Right-to-left|Slow network|No network|Tablet size|First run in under a minute|Test it with five people|Fix what the five people found|Measure who finishes",
            "Sign in with e-mail|Sign in with a passkey|Sign in with a code|Create an account|Forgot the password|Add a second account|Switch accounts|Sign out|Delete the account|Show which account is in use|Personal, Studio and Client side by side|Refuse a weak password|Lock after ten tries|Say why a sign-in failed",
            "Haptics on the main button|Shorter words on the last screen|Icon for the store|Pictures for the store|Move the progress dots|A sound that can be turned off|Animate the last step|Say what is new|Ask for a review, once|Check every string|Try it on a small phone",
        ],
        done: &[31, 30, 29, 27, 26, 26, 25, 24, 23, 22, 21, 20, 20, 19, 18, 17, 17, 17, 13, 12, 12, 11, 10, 10, 9, 8, 7, 6, 5, 4, 3, 3, 2, 1, 0],
    },
    Side {
        id: "search", name: "Search v2", color: Some("rose"), start: -9, first: 178, still: 5, who: &[],
        steps: &[("ix", "Index", -9, 12, None), ("rk", "Ranking", 13, 30, None), ("op", "Open to all", 31, 45, None)],
        titles: &[
            "Index the titles|Index the descriptions|Index the comments|Update the index on every write|Rebuild the index without stopping|Leave out what was deleted|Index 100,000 documents|Keep accents and find without them|Say how old the index is",
            "Exact key first|Titles before descriptions|Newer before older|Words that are close|Two words in any order|A typo still finds it|Show why it matched|Compare with the old search|Fifty searches with known answers|Answer in less than 50 ms",
            "Open it to the team|Open it to one customer in ten|A switch to go back|Watch the empty answers|Write the help page|Remove the old search|Announce it",
        ],
        done: &[8, 7, 6, 5],
    },
    Side {
        id: "docs", name: "Docs site", color: None, start: -37, first: 1, still: 0, who: &["pm"],
        steps: &[],
        titles: &["Move the pages to one folder|One menu for every page|Search inside the docs|Page about webhooks|Page about keys|Page about errors|Copy button on every example|Dark theme|Link to edit a page|Page that was not found|Test every example|Pictures in both themes|Page about limits|Page about billing|Page about accounts|Glossary|Versions of the docs|Feedback on each page|Short links|Printable pages"],
        done: &[36, 34, 31, 29, 22, 15, 12, 10, 9, 7, 5, 2],
    },
];

const BODIES: [(u32, &str); 20] = [
    (
        58,
        "Every delivery carries a signature, so a receiver can tell that it came from us. Verifying takes the same time whether the signature is right or wrong.",
    ),
    (
        61,
        "The page of an endpoint says how many retries are left today, and when the count starts again.",
    ),
    (
        72,
        "Two firms answered. The audit needs one of them by Friday to be ready before the holidays.",
    ),
    (
        62,
        "A receiver changes its key without losing a delivery: for a while, both keys sign.",
    ),
    (
        64,
        "One function in the Node SDK says whether a delivery is ours, with the raw body and the header.",
    ),
    (
        66,
        "One page: what the header looks like, how to verify it by hand, and what to do when it fails.",
    ),
    (
        70,
        "Broken bodies, repeated deliveries and slow answers, sent from outside our network.",
    ),
    (
        69,
        "The log writes every time in UTC. It should be the time of the person who reads it.",
    ),
    (
        67,
        "A payload with an old timestamp is refused, so nobody can send a captured one again. Waits for KAN-58.",
    ),
    (
        71,
        "Every read of a signing key leaves a line: who, when and from where.",
    ),
    (
        73,
        "What the audit firm finds, one ticket for each. Waits for KAN-70 and KAN-72.",
    ),
    (
        75,
        "Deliveries a day, with the ones that failed, for the last 30 days.",
    ),
    (76, "Failed, waiting and delivered, one tap each."),
    (
        79,
        "A new endpoint says how to send the first delivery, instead of an empty table.",
    ),
    (78, "Some receivers can only check public-key signatures."),
    (80, "The deliveries on screen, as a file."),
    (81, "To see at a glance which bytes were signed."),
    (82, "Someone who can see one endpoint and nothing else."),
    (83, "Move, open and retry without the mouse."),
    (84, "A post and an e-mail, on the day it opens."),
];

const LABELS: [(u32, &[&str]); 11] = [
    (58, &["security", "api"]),
    (61, &["dashboard"]),
    (72, &["security"]),
    (62, &["security", "api"]),
    (64, &["sdk"]),
    (66, &["docs"]),
    (70, &["security"]),
    (69, &["dashboard", "bug"]),
    (67, &["api"]),
    (71, &["security"]),
    (73, &["security"]),
];

/// What a ticket comes after.
const AFTER: [(u32, &[u32]); 2] = [(67, &[58]), (73, &[70, 72])];

/// What done means, with the proof of what is met.
#[rustfmt::skip]
const CRITERIA: [(u32, &[(&str, &str)]); 5] = [
    (58, &[("Every delivery carries the signature header", "sign.ts, 9 tests"), ("Verifying takes the same time, right or wrong", "12 tests"), ("A wrong signature is refused with a 401", "2,000 tries"), ("A delivery is at most 5 ms slower", "1.8 ms"), ("Both keys work during a rotation", "")]),
    (61, &[("It says how many retries are left today", "Picture 1"), ("It says when the count starts again", "Picture 1"), ("Under 10 % left, it warns", "3 tests"), ("An endpoint without a limit says so", "2 tests"), ("It reads well at 390 px", "Picture 2"), ("A screen reader hears the number", "1 test")]),
    (72, &[("Two offers to compare", "2 files"), ("One firm is chosen", ""), ("The contract is signed", "")]),
    (62, &[("Two keys can be active at once", "7 tests"), ("Both sign while they are", "4 tests"), ("No delivery is lost during a rotation", ""), ("The old key stops when its time is over", "")]),
    (64, &[("One call says whether a delivery is ours", "11 tests"), ("It takes the raw body", "2 tests"), ("A wrong header has a clear error", "6 tests"), ("Types for TypeScript", "tsc"), ("Every test passes on Node 20, 22 and 24", "")]),
];

/// The steps of a plan, how many are done, and what is being done now.
#[rustfmt::skip]
const PLANS: [(u32, &[&str], usize, &str); 8] = [
    (58, &["Read how others sign", "Sign the raw body", "Verify in constant time", "Measure the cost", "Overlap of two keys", "QA Engineer checks it"], 4, ""),
    (61, &["Read the count from the worker", "Draw it on the page", "Warn under 10 %", "Phone size", "QA Engineer checked it"], 5, ""),
    (72, &["Ask three firms", "Compare what they offer", "Choose one", "Sign"], 2, ""),
    (62, &["Two active keys in the store", "Sign with both", "Read both when verifying", "Test the overlap", "Retire the old key", "QA Engineer checks it"], 3, "Writing the overlap test"),
    (64, &["Read the header", "Verify the raw body", "Clear errors", "Types", "Run the tests", "Publish"], 4, "Running the tests, 61 of 96"),
    (66, &["Collect the questions", "Write the page", "Try the examples", "Backend Engineer reads it"], 1, "Writing the header page"),
    (70, &["Repeated deliveries", "Slow answers", "Broken payloads", "Too many at once", "Write what was found"], 2, "Trying 40 broken payloads"),
    (69, &["See it happen", "Use the reader's time zone", "Fix the export too", "QA Engineer checks it"], 3, "Checking it in three time zones"),
];

/// The sessions at work, their ticket, who, and minutes since their turn began.
pub const RUNNING: [(&str, u32, &str, i64); 5] = [
    ("demo-rotate-keys", 62, "backend-engineer", 4),
    ("demo-node-sdk", 64, "frontend-engineer", 11),
    ("demo-header-page", 66, "product-manager", 2),
    ("demo-attack-endpoint", 70, "qa-engineer", 26),
    ("demo-time-zone", 69, "qa-engineer", 7),
];

fn who(short: &str) -> Option<&'static str> {
    AGENTS
        .iter()
        .find(|(id, _)| *id == short)
        .map(|(_, name)| *name)
}

struct Clock(DateTime<Utc>);

impl Clock {
    fn text(at: DateTime<Utc>) -> String {
        at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    /// That many minutes ago.
    fn ago(&self, minutes: i64) -> String {
        Self::text(self.0 - Duration::minutes(minutes))
    }

    /// `days` ago, at a time of the working day that `seed` picks.
    fn day(&self, days: i64, seed: u32) -> String {
        let minutes = 9 * 60 + i64::from(seed * 37 % 300);
        let midnight = (self.0 - Duration::days(days))
            .date_naive()
            .and_time(NaiveTime::MIN);
        Self::text(midnight.and_utc() + Duration::minutes(minutes))
    }

    fn date(&self, from_today: i64) -> String {
        (self.0 + Duration::days(from_today))
            .date_naive()
            .to_string()
    }
}

/// The columns a ticket went through, by the days it entered each.
fn activity(clock: &Clock, id: &str, number: u32, row: &Row, created: i64) -> Vec<Value> {
    let (_, _, status, _, short, moved) = *row;
    let actor = who(short).unwrap_or("product-manager");
    let entry = |seq: usize, kind: &str, actor: &str, at: String, changes: Value| json!({ "id": format!("{id}-a{seq}"), "ticket_id": id, "seq": seq, "type": kind, "actor": actor, "at": at, "changes": changes });
    let status_line = |from: &str, to: &str| json!([{ "field": "status", "from": from, "to": to }]);
    let mut lines = vec![entry(
        1,
        "ticket.created",
        "product-manager",
        clock.day(created, number),
        json!([{ "field": "status", "from": null, "to": "backlog" }]),
    )];
    let mut push = |kind: &str, actor: &str, at: String, changes: Value| {
        lines.push(entry(lines.len() + 1, kind, actor, at, changes));
    };
    let todo = (moved + 2).min(created);
    match status {
        "backlog" => {}
        "todo" => push(
            "ticket.moved",
            "user",
            clock.day(moved, number + 1),
            status_line("backlog", "todo"),
        ),
        "done" => {
            push(
                "ticket.moved",
                "user",
                clock.day(todo, number + 1),
                status_line("backlog", "todo"),
            );
            push(
                "ticket.moved",
                actor,
                clock.day((moved + 1).min(created), number + 2),
                status_line("todo", "in_progress"),
            );
            push(
                "ticket.moved",
                actor,
                clock.day(moved, number),
                status_line("in_progress", "done"),
            );
        }
        _ => {
            push(
                "ticket.moved",
                "user",
                clock.day(todo, number + 1),
                status_line("backlog", "todo"),
            );
            let started = [
                (58, 314),
                (61, 264),
                (62, 200),
                (64, 150),
                (66, 45),
                (70, 95),
                (69, 180),
            ];
            let started = started
                .iter()
                .find(|(n, _)| *n == number)
                .map_or(300, |(_, ago)| *ago);
            push(
                "ticket.moved",
                actor,
                clock.ago(started),
                status_line("todo", "in_progress"),
            );
            if status == "in_review" {
                let ago = [(58, 19), (61, 40), (69, 30)];
                let ago = ago
                    .iter()
                    .find(|(n, _)| *n == number)
                    .map_or(60, |(_, ago)| *ago);
                push(
                    "ticket.moved",
                    actor,
                    clock.ago(ago),
                    status_line("in_progress", "in_review"),
                );
            }
        }
    }
    if short == "you" {
        push(
            "ticket.updated",
            "product-manager",
            clock.day(moved, number + 3),
            json!([{ "field": "assignee", "from": null, "to": "user" }]),
        );
    }
    lines
}

fn question(clock: &Clock, id: &str, minutes: i64, asked: Value, why: &str) -> Value {
    let at = (clock.0 - Duration::minutes(minutes)).timestamp_millis();
    json!({
        "id": format!("{id}-ask"), "ticket_id": id, "parent_id": null, "author": "backend-engineer", "created_at": clock.ago(minutes),
        "body": format!("Needs you: {}", asked["question"].as_str().unwrap()),
        "question": { "session_id": format!("demo-ask-{id}"), "question_id": format!("demo-question-{id}"), "questions": [asked],
            "about": { "ticket": id, "blocks": [], "class": "scope", "why": why }, "asked_at": at },
    })
}

fn comments(clock: &Clock, id: &str, number: u32) -> Vec<Value> {
    let say = |n: usize, author: &str, minutes: i64, body: &str| json!({ "id": format!("{id}-c{n}"), "ticket_id": id, "parent_id": null, "author": author, "created_at": clock.ago(minutes), "body": body });
    match number {
        58 => vec![
            say(
                1,
                "product-manager",
                22 * 60,
                "Two receivers want to verify by hand, so the header has to stay simple: a timestamp, and one signature for each key.",
            ),
            say(
                2,
                "backend-engineer",
                46,
                "Signing is in. The body is signed before anything parses it, so every language gets the same bytes. A 200 KB payload takes 1.8 ms more.",
            ),
            say(
                3,
                "qa-engineer",
                28,
                "I changed one byte in 2,000 payloads. All of them were refused.",
            ),
            question(
                clock,
                id,
                18,
                json!({
                    "header": "Overlap", "question": "How long should both keys work?", "multi_select": false,
                    "options": [
                        { "label": "7 days", "description": "Fine for receivers that release every week" },
                        { "label": "30 days", "description": "Covers a monthly release", "recommended": true },
                        { "label": "90 days", "description": "Safe for slow receivers, harder to defend" },
                    ],
                }),
                "After a rotation, every delivery is signed with the old and the new key for this long. More days give receivers time to change. They also keep the old key alive.",
            ),
        ],
        61 => vec![
            say(
                1,
                "product-manager",
                4 * 24 * 60,
                "People open the log to find out whether a delivery will be tried again. This number answers it.",
            ),
            say(
                2,
                "qa-engineer",
                41,
                "Checked in Chrome and Safari, light and dark. The number is right after a retry by hand too.",
            ),
        ],
        72 => vec![say(
            1,
            "product-manager",
            3 * 24 * 60,
            "Northwall can start on the 21st. Fairlead is cheaper, and would leave us past Dec 30.",
        )],
        77 => vec![question(
            clock,
            id,
            120,
            json!({
                "header": "Reads", "question": "Read from both, or only from the new one?", "multi_select": false,
                "options": [
                    { "label": "Both", "description": "Every answer is compared, and takes twice the time", "recommended": true },
                    { "label": "Only the new one", "description": "Faster, and a difference is found later" },
                ],
            }),
            "The new database has every row since Dec 1. Two of 40,000 differed last night.",
        )],
        _ => Vec::new(),
    }
}

/// `id` of a ticket of this world.
pub fn id(number: u32) -> String {
    format!("ticket-{number}")
}

fn ticket(clock: &Clock, project: &str, row: &Row, order: usize, created: i64) -> Value {
    let (number, title, status, milestones, short, _) = *row;
    let after: Option<Vec<String>> = AFTER
        .iter()
        .find(|(n, _)| *n == number)
        .map(|(_, before)| before.iter().map(|before| id(*before)).collect());
    let id = id(number);
    let of = |list: &[(u32, &'static str)]| {
        list.iter()
            .find(|(n, _)| *n == number)
            .map(|(_, text)| *text)
    };
    let mut activity = activity(clock, &id, number, row, created);
    let comments = comments(clock, &id, number);
    for comment in &comments {
        activity.push(json!({
            "id": format!("{id}-a{}", activity.len() + 1), "ticket_id": id, "seq": activity.len() + 1, "type": "comment.created",
            "actor": comment["author"], "at": comment["created_at"], "comment_id": comment["id"],
        }));
    }
    activity.sort_by_key(|entry| entry["at"].as_str().unwrap().to_string());
    for (n, entry) in activity.iter_mut().enumerate() {
        entry["seq"] = json!(n + 1);
        entry["id"] = json!(format!("{id}-a{}", n + 1));
    }
    if let Some((session, _, _, _)) = RUNNING.iter().find(|(_, n, _, _)| *n == number) {
        let last = activity
            .iter_mut()
            .rfind(|entry| entry["actor"] != "user")
            .unwrap();
        last["session_id"] = json!(session);
        last["turn_id"] = json!(format!("{session}-turn-1"));
    }
    let into = |stage: &str| {
        let entered = |entry: &&Value| entry["changes"][0]["to"] == stage;
        activity
            .iter()
            .find(entered)
            .map(|entry| entry["at"].clone())
    };
    let met_at = clock.ago(if number == 61 { 41 } else { 50 });
    let criteria = CRITERIA
        .iter()
        .find(|(n, _)| *n == number)
        .map_or(&[][..], |(_, list)| list);
    let criteria: Vec<Value> = criteria
        .iter()
        .enumerate()
        .map(|(n, (text, proof))| match proof.is_empty() {
            true => json!({ "id": format!("{id}-k{}", n + 1), "text": text, "met": false }),
            false => json!({ "id": format!("{id}-k{}", n + 1), "text": text, "met": true, "proof": { "text": proof }, "by": who(short), "at": met_at }),
        })
        .collect();
    let mut ticket = json!({
        "id": id, "key": format!("KAN-{number}"), "title": title.trim_start_matches('!'), "description": of(&BODIES).unwrap_or_default(),
        "status": status, "priority": if title.starts_with('!') { "high" } else { "medium" }, "assignee": who(short),
        "labels": LABELS.iter().find(|(n, _)| *n == number).map_or(&[][..], |(_, labels)| labels),
        "project_id": project, "order": order, "created_by": "product-manager",
        "created_at": activity[0]["at"], "updated_at": activity.last().unwrap()["at"],
        "started_at": into("in_progress"), "done_at": into("done"),
        "due_at": (number == 72).then(|| clock.date(3)),
        "milestone_ids": milestones.split(',').filter(|id| !id.is_empty()).collect::<Vec<_>>(),
        "criteria": criteria, "comments": comments, "activity": activity,
    });
    if let Some(after) = after {
        ticket["after_ids"] = json!(after);
    }
    ticket
}

fn milestone(clock: &Clock, project: &str, step: &Step, order: usize) -> Value {
    let (id, name, start, due, completed) = *step;
    let written = clock.day(38, 0);
    json!({
        "id": id, "project_id": project, "name": name, "description": "", "order": order,
        "start_at": clock.date(start), "target_at": clock.date(due),
        "completed_at": completed.map(|day| clock.day(-day, 250)), "completed_by": completed.map(|_| "user"),
        "created_at": written, "updated_at": completed.map_or(written.clone(), |day| clock.day(-day, 250)),
    })
}

/// The board file's content and the plans', as if `now` were the moment of the
/// approved boards.
pub fn board(now: DateTime<Utc>) -> Board {
    let clock = Clock(now);
    let (mut tickets, mut projects, mut milestones) = (Map::new(), Map::new(), Map::new());
    let mut project = |id: &str, name: &str, color: Option<&str>, about: &str, created: i64| {
        let at = clock.day(created, 0);
        let row = json!({ "id": id, "name": name, "description": about, "lead": "product-manager", "color": color, "created_at": at, "updated_at": at });
        projects.insert(id.to_string(), row);
    };
    project(
        "webhooks",
        "Webhooks v2",
        Some("blue"),
        "Deliveries a receiver can trust, and a page that says what happened to each one.",
        50,
    );
    let steps: [Step; 4] = [
        ("rp", "Retry policy", -36, -14, Some(-14)),
        ("sp", "Signed payloads", -14, 5, None),
        ("sa", "Security audit", -8, 15, None),
        ("ga", "Dashboard GA", -1, 21, None),
    ];
    let mut add = |project: &str, row: &Row, created: i64| {
        let ticket = ticket(&clock, project, row, tickets.len() + 1, created);
        tickets.insert(id(row.0), ticket);
    };
    let mut steps_of = |project: &str, steps: &[Step]| {
        for (index, step) in steps.iter().enumerate() {
            milestones.insert(
                step.0.to_string(),
                milestone(&clock, project, step, index + 1),
            );
        }
    };
    steps_of("webhooks", &steps);
    for row in &WEBHOOKS {
        add("webhooks", row, (row.5 + 9).min(37));
    }
    for (side, created) in SIDES.iter().zip([45, 42, 40, 38]) {
        project(side.id, side.name, side.color, "", created);
        steps_of(side.id, side.steps);
        let mut titles = side
            .titles
            .iter()
            .enumerate()
            .flat_map(|(step, titles)| titles.split('|').map(move |title| (step, title)));
        for index in 0.. {
            let Some((step, title)) = titles.next() else {
                break;
            };
            let who = |index: usize| match side.who {
                [] => "",
                who => who[index % who.len()],
            };
            let done = side.done.get(index).copied();
            // The one that asks is in review; what comes after it waits.
            let (status, moved) = match (done, index - side.done.len().min(index)) {
                (Some(ago), _) => ("done", ago),
                (None, 0) if side.id == "billing" => ("in_review", 0),
                (None, 0) if side.still == 0 => ("in_progress", 0),
                (None, 1..=3) if side.still == 0 => ("todo", 1 + index as i64 % 4),
                _ => ("backlog", side.still.max(6)),
            };
            let milestones = side.steps.get(step).map_or("", |step| step.0);
            let created = match done {
                Some(ago) => (ago + 6).min(-side.start),
                None => (moved + 8).min(-side.start),
            };
            let number = match status {
                "in_review" => 77,
                _ => side.first + index as u32,
            };
            let row = (
                number,
                title,
                status,
                milestones,
                if done.is_some() || status != "backlog" {
                    who(index)
                } else {
                    ""
                },
                moved,
            );
            add(side.id, &row, created);
        }
    }
    let mut board: Board = serde_json::from_value(json!({
        "version": 4, "next_number": 204, "tickets": tickets, "projects": projects, "releases": {}, "milestones": milestones,
    }))
    .unwrap();
    for (number, steps, done, doing) in PLANS {
        let running = RUNNING.iter().find(|(_, n, _, _)| *n == number);
        let minutes = running.map_or(50, |(_, _, _, since)| since / 2);
        let steps: Vec<Value> = steps
            .iter()
            .enumerate()
            .map(|(n, title)| {
                let state = match n {
                    _ if n < done => "done",
                    _ if n == done && number != 72 => "doing",
                    _ => "todo",
                };
                json!({ "id": format!("{}-p{}", id(number), n + 1), "title": title, "state": state })
            })
            .collect();
        let by = running.map(|(_, _, who, _)| *who);
        let by = by.or(board.tickets[&id(number)]
            .assignee
            .as_deref()
            .filter(|by| *by != "user"));
        let plan: Plan = serde_json::from_value(json!({
            "steps": steps, "doing": (!doing.is_empty()).then_some(doing), "session_id": running.map(|(session, _, _, _)| session),
            "by": by.unwrap_or("product-manager"), "at": if number == 72 { clock.day(3, 0) } else { clock.ago(minutes) },
        }))
        .unwrap();
        board.plans.insert(id(number), plan);
    }
    board
}

/// Write the board's files into the worker's data folder.
pub fn write(board: &Board, folder: &std::path::Path) {
    std::fs::create_dir_all(folder).unwrap();
    let plans = json!({ "version": 1, "plans": serde_json::to_value(&board.plans).unwrap() });
    let board = serde_json::to_string_pretty(board).unwrap();
    std::fs::write(folder.join("board.json"), board).unwrap();
    std::fs::write(folder.join("plans.json"), plans.to_string()).unwrap();
}

/// The configuration this world runs with: four agents on Webhooks v2, two on
/// Billing migration.
pub fn config() -> KanbanConfig {
    let rule = |assignee: &str, projects: Value| json!({ "assignee": assignee, "model": "demo/model", "projects": projects });
    let at = |project: &str, root: &str, max: u32| json!({ "project": project, "root": root, "max_running": max });
    iii_kanban::config::normalize(&json!({
        "data_path": "/var/lib/kanban", "agents_path": "/var/lib/agents",
        "dispatch": [
            rule("backend-engineer", json!([at("Webhooks v2", "/srv/webhooks", 2), at("Billing migration", "/srv/billing", 2)])),
            rule("frontend-engineer", json!([at("Webhooks v2", "/srv/webhooks-web", 1)])),
            rule("qa-engineer", json!([at("Webhooks v2", "/srv/webhooks-qa", 1)])),
        ],
    }))
}
