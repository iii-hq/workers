//! A change made inside an agent's turn records that agent's session; a person's change records none; and the
//! links of a ticket follow from its activity.

use iii_kanban::board::{
    BoardContext, CreateCommentInput, CreateTicketInput, UpdatePatch, create_comment,
    create_ticket, find_ticket, update_ticket,
};
use iii_kanban::config::Column;
use iii_kanban::functions::{TicketCreateInput, TicketUpdateInput};
use iii_kanban::session_links::{LinksFilter, Said, links, ticket_links};
use iii_kanban::store::Board;
use iii_sdk::InvocationCtx;

fn context() -> BoardContext {
    BoardContext {
        prefix: "KAN".into(),
        default_status: "backlog".into(),
        done_status: "done".into(),
        canceled_status: None,
        columns: [("backlog", "Backlog"), ("todo", "To do"), ("done", "Done")]
            .into_iter()
            .map(|(id, label)| Column {
                id: id.into(),
                label: label.into(),
                stage: None,
            })
            .collect(),
        priorities: ["low", "medium", "high", "urgent"]
            .into_iter()
            .map(String::from)
            .collect(),
    }
}

/// The invocation an agent's call arrives as: the harness's turn baggage on it.
fn agent_call(session: &str, turn: &str) -> InvocationCtx {
    InvocationCtx {
        function_id: "kanban::ticket::update".into(),
        invocation_id: "inv-1".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: Some(format!(
            "iii.session.id={session},iii.message.id={turn},iii.tag.kind=harness.turn"
        )),
    }
}

#[tokio::test]
async fn an_agents_change_records_its_session_and_a_persons_does_not() {
    let mut board = Board::default();
    let ctx = context();
    let created = create_ticket(
        &mut board,
        &CreateTicketInput {
            title: "Charge overages through Stripe".into(),
            ..CreateTicketInput::default()
        },
        &ctx,
        "2026-11-19T10:00:00.000Z",
    )
    .expect("created by a person");

    // Two agent sessions work the ticket; the first one twice.
    let id = created.id.clone();
    iii_sdk::scope(agent_call("console-7f3a-kan-45", "t_1"), async {
        let patch = UpdatePatch {
            status: Some("todo".into()),
            ..UpdatePatch::default()
        };
        update_ticket(
            &mut board,
            &id,
            &patch,
            "deepwork-lead",
            &ctx,
            "2026-11-19T10:01:00.000Z",
        )
        .unwrap();
    })
    .await;
    iii_sdk::scope(agent_call("kan45-retry", "t_9"), async {
        create_comment(
            &mut board,
            &CreateCommentInput {
                ticket_id: "KAN-1".into(),
                body: "Fixed the rounding.".into(),
                parent_id: None,
                author: Some("deepwork-impl".into()),
            },
            "2026-11-19T10:02:00.000Z",
        )
        .unwrap();
    })
    .await;
    iii_sdk::scope(agent_call("console-7f3a-kan-45", "t_2"), async {
        let patch = UpdatePatch {
            priority: Some("high".into()),
            ..UpdatePatch::default()
        };
        update_ticket(
            &mut board,
            &id,
            &patch,
            "deepwork-lead",
            &ctx,
            "2026-11-19T10:03:00.000Z",
        )
        .unwrap();
    })
    .await;

    let ticket = find_ticket(&board, &id).unwrap().clone();
    let created_entry = &ticket.activity[0];
    assert_eq!(
        created_entry.session_id, None,
        "a person's change carries no session"
    );
    assert!(
        ticket.activity[1..]
            .iter()
            .all(|entry| entry.session_id.is_some()),
        "every agent change carries its session"
    );

    let rows = ticket_links(&ticket);
    assert_eq!(rows.len(), 2, "one row per session, not per change");
    assert_eq!(rows[0].session_id, "console-7f3a-kan-45");
    assert_eq!(rows[0].writes, 2);
    assert_eq!(rows[0].first_at, "2026-11-19T10:01:00.000Z");
    assert_eq!(rows[0].last_at, "2026-11-19T10:03:00.000Z");
    assert_eq!(rows[0].turn_id.as_deref(), Some("t_2"));
    assert_eq!(rows[0].actor, "deepwork-lead");
    assert_eq!(rows[1].session_id, "kan45-retry");
    assert_eq!(rows[1].last_action, "comment.created");

    let by_session = links(
        &board,
        &LinksFilter {
            session_id: Some("kan45-retry".into()),
            ..LinksFilter::default()
        },
    );
    assert_eq!(by_session.len(), 1);
    assert_eq!(by_session[0].ticket_key, "KAN-1");
    assert!(
        links(
            &board,
            &LinksFilter {
                project_id: Some("no-such-project".into()),
                ..LinksFilter::default()
            }
        )
        .is_empty(),
        "an unknown project matches nothing"
    );
}

/// An agent outside iii says its conversation beside what the function takes, whose own fields are read as before.
#[test]
fn a_call_takes_a_conversation_beside_its_input() {
    let call: Said<TicketUpdateInput> = serde_json::from_value(serde_json::json!({
        "id": "KAN-1", "parent": null, "release": "December", "session_id": "s-1", "_caller_worker_id": "w",
    }))
    .unwrap();
    assert_eq!(call.session_id.as_deref(), Some("s-1"));
    let asked = call.asked;
    assert_eq!((asked.parent, asked.project), (Some(None), None));
    assert_eq!(asked.release, Some(Some("December".into())));

    let schema = |of| serde_json::to_value(of).unwrap();
    let alone = schema(schemars::schema_for!(TicketCreateInput));
    let mut said = schema(schemars::schema_for!(Said<TicketCreateInput>));
    let about = said["properties"]
        .as_object_mut()
        .unwrap()
        .remove("session_id")
        .unwrap();
    assert!(
        about["description"]
            .as_str()
            .unwrap()
            .contains("printenv III_SESSION_ID")
    );
    for of in ["title", "type", "required", "properties"] {
        assert_eq!(said[of], alone[of], "{of}");
    }
}

#[test]
fn an_activity_entry_without_a_session_still_reads_from_an_older_board_file() {
    let entry: iii_kanban::store::Activity = serde_json::from_value(serde_json::json!({
        "id": "a1", "ticket_id": "t1", "seq": 1, "type": "ticket.created", "actor": "user", "at": "2026-01-01T00:00:00.000Z"
    }))
    .unwrap();
    assert_eq!(entry.session_id, None);
    let written = serde_json::to_value(&entry).unwrap();
    assert!(
        written.get("session_id").is_none(),
        "no session, no field: the file stays as it was"
    );
}

/// `session_ids`: a conversation and its subagents in one call, each row naming its session.
#[tokio::test]
async fn links_for_many_sessions() {
    let mut board = Board::default();
    let ctx = context();
    for title in ["Warehouse retry policy", "Retry jitter", "Unrelated"] {
        create_ticket(
            &mut board,
            &CreateTicketInput {
                title: title.into(),
                ..CreateTicketInput::default()
            },
            &ctx,
            "2026-12-08T10:00:00.000Z",
        )
        .unwrap();
    }
    // The conversation and its second subagent work KAN-1, the first subagent KAN-2, another session KAN-3.
    for (session, key, at) in [
        ("chat-main", "KAN-1", "2026-12-08T10:01:00.000Z"),
        ("chat-main-sub-1", "KAN-2", "2026-12-08T10:02:00.000Z"),
        ("someone-else", "KAN-3", "2026-12-08T10:03:00.000Z"),
        ("chat-main-sub-2", "KAN-1", "2026-12-08T10:04:00.000Z"),
    ] {
        iii_sdk::scope(agent_call(session, "t_1"), async {
            create_comment(
                &mut board,
                &CreateCommentInput {
                    ticket_id: key.into(),
                    body: "Working on it.".into(),
                    parent_id: None,
                    author: Some("backend-engineer".into()),
                },
                at,
            )
            .unwrap();
        })
        .await;
    }

    let family = |ids: &[&str]| LinksFilter {
        session_ids: Some(ids.iter().map(|id| id.to_string()).collect()),
        ..LinksFilter::default()
    };
    let rows = links(
        &board,
        &family(&["chat-main", "chat-main-sub-1", "chat-main-sub-2"]),
    );
    let pairs: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.ticket_key.as_str(), row.session_id.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("KAN-1", "chat-main"),
            ("KAN-1", "chat-main-sub-2"),
            ("KAN-2", "chat-main-sub-1"),
        ]
    );

    // session_id joins the set; an empty set matches nothing rather than everything.
    let both = links(
        &board,
        &LinksFilter {
            session_id: Some("someone-else".into()),
            ..family(&["chat-main-sub-1"])
        },
    );
    assert_eq!(both.len(), 2);
    assert!(links(&board, &family(&[])).is_empty());
    assert_eq!(links(&board, &LinksFilter::default()).len(), 4);

    // As a request gives them: session_id and session_ids together are the union;
    // blank entries are dropped, the rest trimmed.
    let request = |session_id: Option<&str>, session_ids: &[&str]| {
        LinksFilter::default().with_sessions(
            session_id.map(String::from),
            Some(session_ids.iter().map(|id| id.to_string()).collect()),
        )
    };
    let union = links(
        &board,
        &request(
            Some("someone-else"),
            &["chat-main-sub-1", "", "  ", " chat-main "],
        ),
    );
    let pairs: Vec<(&str, &str)> = union
        .iter()
        .map(|row| (row.ticket_key.as_str(), row.session_id.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("KAN-1", "chat-main"),
            ("KAN-2", "chat-main-sub-1"),
            ("KAN-3", "someone-else"),
        ]
    );
    // Blanks only match nothing, as an empty list does; with session_id, that one.
    assert!(links(&board, &request(None, &["", " "])).is_empty());
    let alone = links(&board, &request(Some("someone-else"), &["", " "]));
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0].session_id, "someone-else");
    // A blank session_id is no filter at all.
    assert_eq!(
        links(
            &board,
            &LinksFilter::default().with_sessions(Some(" ".into()), None)
        )
        .len(),
        4
    );

    // The probe: session_ids is declared in the request schema, capped at 50.
    let schema = serde_json::to_value(schemars::schema_for!(
        iii_kanban::functions::SessionLinksInput
    ))
    .unwrap();
    assert_eq!(schema["properties"]["session_ids"]["maxItems"], 50);
    assert!(schema["properties"]["session_id"].is_object());
}

#[tokio::test]
async fn what_a_person_decides_is_refused_inside_an_agents_turn() {
    use iii_kanban::{limits, milestones};
    assert_eq!(milestones::person_only("completes"), Ok(()));
    assert_eq!(limits::person_only(), Ok(()));
    iii_sdk::scope(agent_call("demo-session", "t_1"), async {
        let refused = milestones::person_only("completes").unwrap_err();
        assert!(refused.starts_with("MILESTONE_PERSON_ONLY: only a person completes a milestone"));
        let refused = limits::person_only().unwrap_err();
        assert!(refused.starts_with("PROJECT_PERSON_ONLY: only a person changes how many"));
    })
    .await;
}
