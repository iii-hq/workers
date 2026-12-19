//! `kanban::ticket::lookup`: many keys confirmed in one call, in any case, with the column's name, and the keys
//! that name no live ticket listed apart.

use iii_kanban::board::{BoardContext, CreateTicketInput, create_ticket, delete_ticket};
use iii_kanban::config::KanbanConfig;
use iii_kanban::functions::{LOOKUP_MAX_KEYS, TicketLookupInput, ticket_lookup_view};
use iii_kanban::store::Board;
use serde_json::json;

fn context(config: &KanbanConfig) -> BoardContext {
    BoardContext {
        prefix: config.id_prefix.clone(),
        default_status: config.default_status.clone(),
        done_status: config.done_status.clone(),
        canceled_status: config.canceled_status.clone(),
        columns: config.columns.clone(),
        priorities: config.priorities.clone(),
    }
}

/// KAN-1 "Warehouse retry policy" (backlog, high), KAN-2 (in progress, assigned) and KAN-3, deleted.
fn acme() -> (Board, KanbanConfig) {
    let config = KanbanConfig::default();
    let ctx = context(&config);
    let mut board = Board::default();
    for (title, status, priority, assignee) in [
        ("Warehouse retry policy", None, Some("high"), None),
        (
            "deliverWithRetry respects retryable()",
            Some("in_progress"),
            None,
            Some("backend-engineer"),
        ),
        ("Old idea", None, None, None),
    ] {
        create_ticket(
            &mut board,
            &CreateTicketInput {
                title: title.into(),
                status: status.map(Into::into),
                priority: priority.map(Into::into),
                assignee: assignee.map(Into::into),
                ..CreateTicketInput::default()
            },
            &ctx,
            "2026-12-08T10:00:00.000Z",
        )
        .unwrap();
    }
    delete_ticket(&mut board, "KAN-3", "user", "2026-12-08T10:05:00.000Z").unwrap();
    (board, config)
}

fn lookup(keys: &[&str], include_deleted: bool) -> TicketLookupInput {
    TicketLookupInput {
        keys: keys.iter().map(|key| key.to_string()).collect(),
        include_deleted,
    }
}

#[test]
fn lookup_mixed_case() {
    let (board, config) = acme();
    let answer = ticket_lookup_view(
        &board,
        &config,
        &lookup(&["kan-1", "KAN-2", "Kan-1"], false),
    )
    .unwrap();
    let wire = serde_json::to_value(&answer).unwrap();
    let kan1 = &board.tickets.values().next().unwrap().id;
    assert_eq!(
        wire["tickets"][0],
        json!({
            "key": "KAN-1",
            "id": kan1,
            "title": "Warehouse retry policy",
            "status": "backlog",
            "status_label": "Backlog",
            "priority": "high",
            "created_at": "2026-12-08T10:00:00.000Z"
        })
    );
    // KAN-2 once, with its column's name and assignee; the repeated KAN-1 is not answered twice.
    assert_eq!(answer.tickets.len(), 2);
    assert_eq!(answer.tickets[1].key, "KAN-2");
    assert_eq!(
        answer.tickets[1].status_label.as_deref(),
        Some("In progress")
    );
    assert_eq!(
        answer.tickets[1].assignee.as_deref(),
        Some("backend-engineer")
    );
    assert!(answer.missing.is_empty());
}

#[test]
fn lookup_missing() {
    let (board, config) = acme();
    let answer = ticket_lookup_view(
        &board,
        &config,
        &lookup(
            &["KAN-9", " kan-1 ", "kan-9", "", "BUG-1", "  ", " kan-77 "],
            false,
        ),
    )
    .unwrap();
    assert_eq!(
        answer
            .tickets
            .iter()
            .map(|t| t.key.as_str())
            .collect::<Vec<_>>(),
        ["KAN-1"]
    );
    // Exactly as asked, a blank key too; once per key whatever its case and spaces,
    // in its first spelling.
    assert_eq!(answer.missing, ["KAN-9", "", "BUG-1", " kan-77 "]);
}

#[test]
fn lookup_first_asked_order_and_duplicates() {
    let (board, config) = acme();
    let kan1 = board
        .tickets
        .values()
        .find(|t| t.key == "KAN-1")
        .unwrap()
        .id
        .clone();
    let answer = ticket_lookup_view(
        &board,
        &config,
        &lookup(
            &["KAN-2", "kan-1", "KAN-2", "kan-2", &kan1, " KAN-1 "],
            false,
        ),
    )
    .unwrap();
    // The order keys were first asked in; a ticket asked again (by key, case or id) is not repeated.
    assert_eq!(
        answer
            .tickets
            .iter()
            .map(|t| t.key.as_str())
            .collect::<Vec<_>>(),
        ["KAN-2", "KAN-1"]
    );
    assert!(answer.missing.is_empty());
}

#[test]
fn lookup_deleted_by_uuid() {
    let (board, config) = acme();
    let kan3 = board
        .tickets
        .values()
        .find(|t| t.key == "KAN-3")
        .unwrap()
        .id
        .clone();
    let live = ticket_lookup_view(&board, &config, &lookup(&[&kan3], false)).unwrap();
    assert!(live.tickets.is_empty());
    assert_eq!(live.missing, std::slice::from_ref(&kan3));
    let all = ticket_lookup_view(&board, &config, &lookup(&[&kan3], true)).unwrap();
    assert!(all.missing.is_empty());
    assert_eq!(all.tickets[0].key, "KAN-3");
    assert_eq!(all.tickets[0].id, kan3);
    assert_eq!(
        all.tickets[0].deleted_at.as_deref(),
        Some("2026-12-08T10:05:00.000Z")
    );
}

#[test]
fn lookup_over_100_refused() {
    let (board, config) = acme();
    let keys: Vec<String> = (1..=LOOKUP_MAX_KEYS + 1)
        .map(|n| format!("KAN-{n}"))
        .collect();
    let too_many = TicketLookupInput {
        keys: keys.clone(),
        include_deleted: false,
    };
    let refused = ticket_lookup_view(&board, &config, &too_many).unwrap_err();
    assert!(refused.contains("between 1 and 100"), "{refused}");
    assert!(ticket_lookup_view(&board, &config, &lookup(&[], false)).is_err());
    let hundred = TicketLookupInput {
        keys: keys[..LOOKUP_MAX_KEYS].to_vec(),
        include_deleted: false,
    };
    let answer = ticket_lookup_view(&board, &config, &hundred).unwrap();
    assert_eq!(answer.tickets.len(), 2);
    assert_eq!(answer.missing.len(), 98);

    // The request schema says so too: the probe and agents read it.
    let schema = serde_json::to_value(schemars::schema_for!(TicketLookupInput)).unwrap();
    assert_eq!(schema["properties"]["keys"]["minItems"], 1);
    assert_eq!(schema["properties"]["keys"]["maxItems"], 100);
    assert_eq!(schema["required"], json!(["keys"]));
}

#[test]
fn lookup_excludes_deleted() {
    let (board, config) = acme();
    let live = ticket_lookup_view(&board, &config, &lookup(&["KAN-3", "KAN-1"], false)).unwrap();
    assert_eq!(live.missing, ["KAN-3"]);
    assert!(live.tickets.iter().all(|t| t.deleted_at.is_none()));

    let all = ticket_lookup_view(&board, &config, &lookup(&["kan-3"], true)).unwrap();
    assert!(all.missing.is_empty());
    assert_eq!(all.tickets[0].key, "KAN-3");
    assert_eq!(
        all.tickets[0].deleted_at.as_deref(),
        Some("2026-12-08T10:05:00.000Z")
    );
    // A live ticket carries no deleted_at at all on the wire.
    let wire = serde_json::to_value(&live).unwrap();
    assert!(wire["tickets"][0].get("deleted_at").is_none());
}
