//! Made-up boards for the tests: a big one for the measurements, and
//! [`boards`], the world of the approved boards.
#![allow(dead_code)]

pub mod boards;

use serde_json::{Value, json};

/// A board file of `count` tickets over 12 projects with 5 milestones each,
/// about 6 KB a ticket: comments, a long activity, a description.
pub fn big(version: u32, count: usize) -> Value {
    let day = |n: usize| {
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-15T14:26:00Z").unwrap()
            - chrono::Duration::minutes(n as i64 * 7 % (400 * 24 * 60));
        at.to_utc()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let words = "Refuse a payload whose signature does not match, and say why in the answer. ";
    let mut tickets = serde_json::Map::new();
    for n in 1..=count {
        let status = [
            "backlog",
            "todo",
            "in_progress",
            "in_review",
            "done",
            "done",
            "canceled",
        ][n % 7];
        let project = n % 12;
        let moved = |seq: usize, to: &str| {
            json!({
                "id": format!("a-{n}-{seq}"), "ticket_id": format!("t-{n}"), "seq": seq, "type": "ticket.moved",
                "actor": "backend-engineer", "at": day(n * 3 + 20 - seq),
                "session_id": format!("session-{}", n % 40), "turn_id": format!("turn-{n}-{seq}"),
                "changes": [{ "field": "status", "from": "todo", "to": to }],
            })
        };
        let mut activity: Vec<Value> = (1..=10).map(|seq| moved(seq, "in_progress")).collect();
        activity.push(moved(11, status));
        let comments: Vec<Value> = (0..4)
            .map(|c| {
                json!({
                    "id": format!("c-{n}-{c}"), "ticket_id": format!("t-{n}"), "parent_id": null,
                    "body": words.repeat(3), "author": "tech-lead", "created_at": day(n * 3 + c),
                })
            })
            .collect();
        let mut ticket = json!({
            "id": format!("t-{n}"), "key": format!("KAN-{n}"), "title": format!("Ticket {n}: sign the payload"),
            "description": words.repeat(8), "status": status, "priority": "medium",
            "assignee": if n % 5 == 0 { "user" } else { "backend-engineer" }, "labels": ["webhooks", "api"],
            "project_id": format!("p-{project}"), "order": n, "created_at": day(n * 3 + 40), "updated_at": day(n * 3),
            "created_by": "tech-lead", "comments": comments, "activity": activity,
        });
        if version >= 4 {
            ticket["milestone_ids"] = json!([format!("m-{project}-{}", n % 5)]);
            ticket["criteria"] = (0..5)
                .map(|c| json!({ "id": format!("k-{n}-{c}"), "text": words.trim(), "met": c % 2 == 0 }))
                .collect();
            if status == "done" {
                ticket["done_at"] = json!(day(n * 3));
            }
            ticket["started_at"] = json!(day(n * 3 + 20));
        }
        tickets.insert(format!("t-{n}"), ticket);
    }
    let named = |id: String, name: String| json!({ "id": id, "name": name, "created_at": day(9000), "updated_at": day(9000) });
    let projects: serde_json::Map<String, Value> = (0..12)
        .map(|p| {
            (
                format!("p-{p}"),
                named(format!("p-{p}"), format!("Project {p}")),
            )
        })
        .collect();
    let mut board = json!({
        "version": version, "next_number": count + 1, "tickets": tickets, "projects": projects, "releases": {},
    });
    if version >= 4 {
        board["milestones"] = (0..60)
            .map(|index| {
                let (p, m) = (index / 5, index % 5);
                let mut milestone = named(format!("m-{p}-{m}"), format!("Milestone {m}"));
                milestone["project_id"] = json!(format!("p-{p}"));
                milestone["order"] = json!(m + 1);
                milestone["target_at"] = json!(format!("2027-0{}-15", m + 1));
                (format!("m-{p}-{m}"), milestone)
            })
            .collect::<serde_json::Map<String, Value>>()
            .into();
    }
    board
}
