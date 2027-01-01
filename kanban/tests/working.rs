//! Who works on which ticket: the running sessions laid over the board.

use iii_kanban::board::{BoardContext, UpdatePatch, find_ticket, update_ticket};
use iii_kanban::config::KanbanConfig;
use iii_kanban::store::{Activity, Board, Change, Comment, Plan, PlanStep, StepState, Ticket};
use iii_kanban::working::{Sessions, Worker, who_works, working_event};
use serde_json::{Value, json};

fn context() -> BoardContext {
    BoardContext::from(&KanbanConfig::default())
}

fn at(minute: u32) -> String {
    format!("2026-12-15T14:{minute:02}:00.000Z")
}

fn ms(minute: u32) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&at(minute))
        .unwrap()
        .timestamp_millis()
}

fn caller(session: &str) -> Option<iii_kanban::session_links::Caller> {
    iii_kanban::session_links::parse_baggage(&format!("iii.session.id={session}"))
}

/// One write: its kind or the field it changed, by whom, of which session and turn.
fn write(kind: &str, to: &str, actor: &str, session: &str, turn: &str, minute: u32) -> Activity {
    let whole = kind.contains('.');
    Activity {
        id: format!("a-{kind}-{minute}"),
        kind: if whole { kind } else { "ticket.updated" }.into(),
        actor: actor.into(),
        at: at(minute),
        changes: (!whole).then(|| {
            vec![Change {
                field: kind.into(),
                to: json!(to),
                ..Change::default()
            }]
        }),
        comment_id: (kind == "comment.created").then(|| to.to_string()),
        session_id: (!session.is_empty()).then(|| session.to_string()),
        turn_id: Some(turn.into()),
        ..Activity::default()
    }
}

fn board(tickets: Vec<(&str, &str, Vec<Activity>)>) -> Board {
    let mut board = Board::empty();
    for (key, status, activity) in tickets {
        let id = format!("id-{key}");
        board.tickets.insert(
            id.clone(),
            Ticket {
                id,
                key: key.into(),
                status: status.into(),
                assignee: Some("backend-engineer".into()),
                activity,
                ..Ticket::default()
            },
        );
    }
    board
}

fn running(sessions: &[(&str, u32)]) -> Sessions {
    let mut found = Sessions::default();
    for (id, minute) in sessions {
        found.began(id, ms(*minute), true);
    }
    found
}

/// `session on key as who: doing` for each worker.
fn told(workers: &[Worker]) -> Vec<String> {
    workers
        .iter()
        .map(|worker| {
            format!(
                "{} on {} as {}: {}",
                worker.session_id,
                worker.ticket_id.trim_start_matches("id-"),
                worker.who,
                worker.doing.as_deref().unwrap_or("-")
            )
        })
        .collect()
}

#[test]
fn a_session_is_on_the_ticket_it_wrote_on_last() {
    let mut board = board(vec![
        (
            "KAN-1",
            "in_progress",
            vec![write("status", "in_progress", "qa", "s1", "t1", 1)],
        ),
        (
            "KAN-2",
            "in_progress",
            vec![
                write("ticket.created", "", "tech-lead", "s2", "t1", 1),
                write("status", "in_progress", "qa", "s1", "t1", 5),
                write("labels", "x", "user", "s3", "t1", 6),
            ],
        ),
        (
            "KAN-3",
            "done",
            vec![write("status", "done", "qa", "s4", "t1", 9)],
        ),
        (
            "KAN-4",
            "canceled",
            vec![write("title", "x", "qa", "s5", "t1", 9)],
        ),
        (
            "KAN-5",
            "in_progress",
            vec![
                write("title", "x", "qa", "s6", "t1", 9),
                write("title", "y", "user", "", "", 10),
            ],
        ),
    ]);
    board.tickets.get_mut("id-KAN-5").unwrap().deleted_at = Some(at(10));
    let all = running(&[
        ("s1", 0),
        ("s2", 1),
        ("s3", 2),
        ("s4", 3),
        ("s5", 4),
        ("s6", 5),
        ("elsewhere", 6),
    ]);
    assert_eq!(
        told(&who_works(&board, &context(), &all)),
        [
            "s1 on KAN-2 as qa: Moved it to In progress",
            // It only created a ticket (s2); a write with no name is the assignee's (s3);
            // done, canceled and deleted tickets have nobody.
            "s3 on KAN-2 as backend-engineer: Changed the labels",
        ]
    );
    assert!(who_works(&board, &context(), &Sessions::default()).is_empty());
}

#[test]
fn what_it_does_is_what_its_own_plan_says() {
    let mut board = board(vec![(
        "KAN-1",
        "in_progress",
        vec![write("status", "in_progress", "qa", "s1", "t1", 1)],
    )]);
    let sessions = running(&[("s1", 0)]);
    let doing = |board: &Board| {
        who_works(board, &context(), &sessions)[0]
            .doing
            .clone()
            .unwrap()
    };
    let mut plan = Plan {
        steps: vec![
            PlanStep {
                title: "Read".into(),
                state: StepState::Done,
                ..PlanStep::default()
            },
            PlanStep {
                title: "Attack it".into(),
                state: StepState::Doing,
                ..PlanStep::default()
            },
        ],
        session_id: Some("before".into()),
        by: "qa".into(),
        at: at(0),
        ..Plan::default()
    };
    board.plans.insert("id-KAN-1".into(), plan.clone());
    assert_eq!(
        doing(&board),
        "Moved it to In progress",
        "the plan is of another session"
    );
    plan.session_id = Some("s1".into());
    board.plans.insert("id-KAN-1".into(), plan.clone());
    assert_eq!(doing(&board), "Attack it");
    plan.doing = Some("Trying 40 broken payloads".into());
    board.plans.insert("id-KAN-1".into(), plan.clone());
    assert_eq!(doing(&board), "Trying 40 broken payloads");

    // Writing the plan of another ticket is going on to it.
    board.tickets.insert(
        "id-KAN-2".into(),
        Ticket {
            id: "id-KAN-2".into(),
            key: "KAN-2".into(),
            status: "todo".into(),
            ..Ticket::default()
        },
    );
    plan.at = at(7);
    plan.doing = None;
    plan.steps.clear();
    board.plans.insert("id-KAN-2".into(), plan);
    assert_eq!(
        told(&who_works(&board, &context(), &sessions)),
        ["s1 on KAN-2 as qa: -"]
    );
}

/// The agent wrote the plan; a person or another agent changing it leaves the agent on the ticket.
#[test]
fn a_plan_that_another_writes_too_keeps_its_agents_at_work() {
    let mut board = board(vec![("KAN-1", "todo", vec![])]);
    let sessions = running(&[("s1", 0), ("s2", 1)]);
    let mut plan = Plan {
        doing: Some("Reading the verifier".into()),
        ..Plan::default()
    };
    // By hand, with no list of who wrote it: the next write keeps its session.
    let mut by_hand = Plan {
        session_id: Some("s1".into()),
        by: "qa".into(),
        at: at(1),
        ..plan.clone()
    };
    by_hand.written(caller("s2"), "tech-lead", &at(2));
    let kept: Vec<&str> = by_hand.writers.iter().map(|w| &*w.session_id).collect();
    assert_eq!(kept, ["s1", "s2"]);

    let mut told_after = |session: Option<&str>, by: &str, minute: u32| {
        plan.written(session.and_then(caller), by, &at(minute));
        board.plans.insert("id-KAN-1".into(), plan.clone());
        told(&who_works(&board, &context(), &sessions))
    };
    let first = "s1 on KAN-1 as qa: Reading the verifier";
    assert_eq!(told_after(Some("s1"), "qa", 2), [first]);
    assert_eq!(told_after(None, "user", 3), [first]);
    assert_eq!(
        told_after(Some("s2"), "tech-lead", 4),
        [
            "s1 on KAN-1 as qa: -",
            "s2 on KAN-1 as tech-lead: Reading the verifier"
        ]
    );
    // It remembers the last ones, in the file alone.
    for n in 0..20 {
        plan.written(caller(&format!("later-{n}")), "qa", &at(5));
    }
    let kept: Vec<&str> = plan.writers.iter().map(|w| w.session_id.as_str()).collect();
    assert_eq!((kept.len(), *kept.last().unwrap()), (8, "later-19"));
    let answered = serde_json::to_value(plan.shown().unwrap()).unwrap();
    assert!(answered.get("writers").is_none(), "{answered}");
}

#[test]
fn a_write_is_said_in_words() {
    let mut ticket = Ticket::default();
    let comment = |id: &str, extra: Value| -> Comment {
        let mut comment =
            json!({ "id": id, "ticket_id": "t", "body": "x", "author": "qa", "created_at": at(1) });
        comment
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(comment).unwrap()
    };
    ticket.comments = vec![
        comment("c1", json!({})),
        comment(
            "c2",
            json!({ "question": { "session_id": "s", "question_id": "q", "questions": [], "asked_at": 1 } }),
        ),
    ];
    let says = |kind: &str, to: &str| {
        iii_kanban::working::in_words(&ticket, &write(kind, to, "qa", "s", "t", 1), &context())
    };
    for (kind, to, expected) in [
        ("comment.created", "c1", "Wrote a comment"),
        ("comment.created", "c2", "Asked a question"),
        ("comment.created", "gone", "Wrote a comment"),
        ("status", "in_review", "Moved it to In review"),
        ("status", "gone_column", "Moved it to gone_column"),
        (
            "criterion",
            "Refuses a wrong signature",
            "Met: Refuses a wrong signature",
        ),
        ("milestone", "Signed payloads", "Put it in Signed payloads"),
        ("due_at", "2026-12-18", "Changed the due date"),
        ("description", "x", "Changed the description"),
        ("ticket.restored", "", "Changed the ticket"),
    ] {
        assert_eq!(says(kind, to), expected);
    }
}

#[test]
fn a_dispatched_session_is_on_its_card_from_the_start() {
    let claim = |seq: u64| {
        let mut entry = write("status", "in_progress", "kanban-dispatch", "", "", 1);
        entry.seq = seq;
        entry
    };
    let mut board = board(vec![
        ("KAN-12", "in_progress", vec![claim(7)]),
        (
            "KAN-13",
            "in_progress",
            vec![write("title", "x", "qa", "dispatch-kan-12-7", "t", 5)],
        ),
    ]);
    let sessions = running(&[
        ("dispatch-kan-12-7", 1),
        ("dispatch-kan-13-9", 1),
        ("dispatch-kan-99-1", 1),
    ]);
    let on = |board: &Board| told(&who_works(board, &context(), &sessions));
    // It wrote on another ticket too: its card is its work.
    assert_eq!(
        on(&board),
        ["dispatch-kan-12-7 on KAN-12 as backend-engineer: -"]
    );
    // Once the card left the dispatch, the session is as any other.
    let patch = UpdatePatch {
        status: Some("in_review".into()),
        ..UpdatePatch::default()
    };
    update_ticket(&mut board, "KAN-12", &patch, "user", &context(), &at(6)).unwrap();
    assert_eq!(
        on(&board),
        ["dispatch-kan-12-7 on KAN-13 as qa: Changed the title"]
    );
}

#[test]
fn when_a_turn_began_is_what_its_own_event_says_or_nothing() {
    let board = board(vec![(
        "KAN-1",
        "in_progress",
        vec![
            write("title", "a", "qa", "s1", "t1", 1),
            write("title", "b", "qa", "s1", "t2", 10),
            write("title", "c", "qa", "s1", "t2", 12),
        ],
    )]);
    let mut found = Sessions::default();
    let since = |sessions: &Sessions| who_works(&board, &context(), sessions)[0].since;
    // Found running at boot: its last change says nothing of its turn.
    found.listed(&[("s1".into(), ms(13))], ms(20));
    assert_eq!(since(&found), None);
    // A step of the turn doesn't either; the next turn does.
    found.began("s1", ms(21), false);
    assert_eq!(since(&found), None);
    // It stopped to ask, and goes on with the answer: that is a new turn.
    found.ended("s1", ms(22));
    found.began("s1", ms(30), true);
    assert_eq!(since(&found), Some(ms(30)));
    found.began("s1", ms(31), false);
    assert_eq!(since(&found), Some(ms(30)));
}

#[test]
fn who_works_is_told_with_the_projects_it_touches() {
    let mut board = board(vec![]);
    board.projects.insert(
        "p1".into(),
        serde_json::from_value(
            json!({ "id": "p1", "name": "Webhooks v2", "created_at": at(0), "updated_at": at(0) }),
        )
        .unwrap(),
    );
    let on = |entries: &[(&str, &str, Option<&str>)]| {
        entries
            .iter()
            .map(|(session, ticket, project)| {
                (
                    session.to_string(),
                    (ticket.to_string(), project.map(String::from)),
                )
            })
            .collect()
    };
    let before = on(&[("s1", "t1", Some("p1")), ("s2", "t2", None)]);
    assert!(working_event(&board, &before, &before).is_none());
    // s1 went to a ticket of p2, s2 ended.
    let event = working_event(&board, &before, &on(&[("s1", "t9", Some("p2"))])).unwrap();
    assert_eq!(event.event, "working.updated");
    assert_eq!(event.project_ids, ["p1", "p2"]);
    assert_eq!(event.projects.len(), 1, "one the board has, by name");
    // One without a project is told too, to whoever follows the whole board.
    let event = working_event(&board, &before, &on(&[("s1", "t1", Some("p1"))])).unwrap();
    assert!(event.project_ids.is_empty());
    assert!(find_ticket(&board, "KAN-1").is_none());
}
