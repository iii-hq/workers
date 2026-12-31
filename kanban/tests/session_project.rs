//! `kanban::sessions::project`: which project a conversation works on, from what the board keeps.
//!
//! `tests/fixtures/session-project.json` is the answer the widget of the Context is tested with. `UPDATE_FIXTURES=1`
//! writes it again.

use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use iii_kanban::config::KanbanConfig;
use iii_kanban::session_project::{About, SessionProject, about, projects_of};
use iii_kanban::store::Board;
use serde_json::{Value, json};

const SESSION: &str = "s-checkout";

/// Wednesday, December 16 2026.
fn now() -> DateTime<Utc> {
    "2026-12-16T14:02:00Z".parse().unwrap()
}

/// So many minutes ago.
fn ago(minutes: i64) -> String {
    let at = now() - Duration::minutes(minutes);
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A board in the making: Acme's.
#[derive(Clone)]
struct Acme(Value);

impl Acme {
    fn new() -> Self {
        let mut board = json!({ "tickets": {}, "projects": {}, "milestones": {}, "releases": {} });
        for (id, name) in [
            ("p-1", "Checkout in one page"),
            ("p-2", "Photos in Storage"),
        ] {
            board["projects"][id] =
                json!({ "id": id, "name": name, "created_at": ago(9000), "updated_at": ago(9000) });
        }
        let mut it = Self(board);
        it.milestone("m-1", "Cart", 1, None);
        it.milestone("m-2", "Checkout", 2, None);
        it.milestone("m-3", "Launch", 3, Some("2026-12-18"));
        for n in 1..=22 {
            let (milestone, status) = match n {
                1..=6 => ("m-1", "done"),
                7..=13 => ("m-2", "done"),
                14..=16 => ("m-2", "todo"),
                _ => ("m-3", "todo"),
            };
            it.ticket(n, "p-1", Some(milestone), status);
        }
        it.name(14, "Gift cards at checkout");
        it.name(15, "Receipt by mail");
        it.ticket(30, "p-2", None, "done");
        it.ticket(31, "p-2", None, "in_progress");
        it
    }

    fn milestone(&mut self, id: &str, name: &str, order: u64, due: Option<&str>) {
        self.0["milestones"][id] = json!({
            "id": id, "project_id": "p-1", "name": name, "order": order, "target_at": due,
            "created_at": ago(9000), "updated_at": ago(9000),
        });
    }

    fn ticket(&mut self, n: u64, project: &str, milestone: Option<&str>, status: &str) {
        let milestones: Vec<_> = milestone.into_iter().collect();
        self.0["tickets"][format!("t-{n}")] = json!({
            "id": format!("t-{n}"), "key": format!("ACME-{n}"), "title": format!("Ticket {n}"), "status": status,
            "priority": "medium", "project_id": project, "milestone_ids": milestones, "order": n,
            "created_at": ago(8000), "updated_at": ago(3000), "activity": [],
        });
    }

    fn name(&mut self, n: u64, title: &str) {
        self.0["tickets"][format!("t-{n}")]["title"] = json!(title);
    }

    /// `session` wrote on a ticket, so many minutes ago; `to`: it moved it.
    fn wrote(&mut self, session: Option<&str>, n: u64, minutes: i64, to: Option<&str>) {
        let ticket = &mut self.0["tickets"][format!("t-{n}")];
        let at = ago(minutes);
        let changes = match to {
            Some(to) => json!([{ "field": "status", "from": ticket["status"], "to": to }]),
            None => json!([{ "field": "description", "from": "a", "to": "b" }]),
        };
        if let Some(to) = to {
            ticket["status"] = json!(to);
        }
        ticket["updated_at"] = json!(at);
        let activity = ticket["activity"].as_array_mut().unwrap();
        activity.push(json!({
            "id": format!("a-{n}-{}", activity.len()), "ticket_id": format!("t-{n}"), "seq": activity.len() + 1,
            "type": if to.is_some() { "ticket.moved" } else { "ticket.updated" }, "actor": "backend", "at": at,
            "changes": changes, "session_id": session,
        }));
    }

    /// The harness told whose the last write on the ticket was.
    fn known(&mut self, n: u64) {
        let ticket = &mut self.0["tickets"][format!("t-{n}")];
        let last = ticket["activity"].as_array_mut().unwrap().last_mut();
        last.unwrap()["session_known"] = json!(true);
    }

    fn found(&self) -> Vec<SessionProject> {
        self.found_for(SESSION)
    }

    fn found_for(&self, session: &str) -> Vec<SessionProject> {
        let mut board: Board = serde_json::from_value(self.0.clone()).unwrap();
        // The plans have a file of their own.
        if let Some(plans) = self.0.get("plans") {
            board.plans = serde_json::from_value(plans.clone()).unwrap();
        }
        projects_of(&board, &KanbanConfig::default(), session, now())
    }

    fn about(&self) -> Option<About> {
        let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        about(self.found(), today, now().timestamp_millis())
    }

    fn on(&self) -> Option<(String, String)> {
        let project = self.found().into_iter().next()?;
        let ticket = project.ticket?;
        let stage = serde_json::to_value(ticket.stage).unwrap();
        Some((ticket.key, stage.as_str().unwrap().to_string()))
    }
}

fn at_work() -> Acme {
    let mut board = Acme::new();
    board.wrote(Some(SESSION), 31, 600, None);
    board.wrote(Some(SESSION), 14, 25, Some("in_progress"));
    board
}

#[test]
fn a_conversation_that_wrote_nothing_has_no_project() {
    let mut board = Acme::new();
    assert_eq!(board.about(), None);
    // Neither a person nor another conversation says anything of this one.
    board.wrote(None, 14, 5, Some("in_progress"));
    board.wrote(Some("s-other"), 15, 4, Some("in_progress"));
    assert_eq!(board.about(), None);
    // And a ticket of no project is none.
    board.ticket(40, "p-1", None, "todo");
    board.0["tickets"]["t-40"]["project_id"] = Value::Null;
    board.wrote(Some(SESSION), 40, 1, Some("in_progress"));
    assert_eq!(board.about(), None);
}

#[test]
fn the_project_it_changed_last_with_its_milestones_and_the_ticket_it_is_on() {
    let answer = at_work().about().unwrap();
    assert_eq!(answer.line, "Checkout in one page, 13 of 22");
    assert!(!answer.quiet);
    let pip = answer.pip.as_ref().unwrap();
    assert_eq!((pip.done, pip.all), (13, 22));
    assert_eq!(pip.text, "13 of 22 tickets are done");

    let project = &answer.params.project;
    let parts: Vec<_> = (project.parts.iter())
        .map(|part| {
            (
                part.name.as_deref().unwrap(),
                part.counts.done,
                part.counts.total,
            )
        })
        .collect();
    assert_eq!(
        parts,
        [("Cart", 6, 6), ("Checkout", 7, 10), ("Launch", 0, 6)]
    );
    assert_eq!(project.due.as_deref(), Some("2026-12-18"));
    assert_eq!(answer.params.today, "2026-12-16");
    let ticket = project.ticket.as_ref().unwrap();
    assert_eq!(
        (ticket.key.as_str(), ticket.title.as_str()),
        ("ACME-14", "Gift cards at checkout")
    );
    assert_eq!(
        (ticket.part, ticket.since),
        (1, now().timestamp_millis() - 25 * 60_000)
    );

    // The one before it is still there, without milestones.
    let more: Vec<_> = answer.params.more.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(more, ["Photos in Storage"]);
    assert!(answer.params.more[0].parts.is_empty());

    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/session-project.json"
    );
    let text = serde_json::to_string_pretty(&answer).unwrap() + "\n";
    if std::env::var("UPDATE_FIXTURES").is_ok() {
        std::fs::write(fixture, &text).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(fixture).unwrap(),
        text,
        "UPDATE_FIXTURES=1 writes it"
    );
}

#[test]
fn the_ticket_goes_from_one_to_the_next() {
    let mut board = at_work();
    let is = |key: &str, stage: &str| Some((key.to_string(), stage.to_string()));
    assert_eq!(board.on(), is("ACME-14", "doing"));
    board.wrote(Some(SESSION), 14, 5, Some("done"));
    assert_eq!(board.on(), is("ACME-14", "done"));
    board.wrote(Some(SESSION), 15, 4, Some("in_progress"));
    assert_eq!(board.on(), is("ACME-15", "doing"));
    // Two at once: one is over, the other goes on.
    board.wrote(Some(SESSION), 16, 3, Some("in_progress"));
    board.wrote(Some(SESSION), 16, 2, Some("in_review"));
    assert_eq!(board.on(), is("ACME-15", "doing"));

    // One left in progress long before says nothing of now.
    let mut board = Acme::new();
    board.wrote(Some(SESSION), 14, 3000, Some("in_progress"));
    board.wrote(Some(SESSION), 15, 5, Some("done"));
    assert_eq!(board.on(), is("ACME-15", "done"));
}

#[test]
fn tickets_it_only_wrote_down_are_a_project_and_no_ticket_at_work() {
    let mut board = Acme::new();
    board.wrote(Some(SESSION), 16, 1, None);
    let project = &board.found()[0];
    assert_eq!(
        (project.name.as_str(), &project.ticket),
        ("Checkout in one page", &None)
    );
}

#[test]
fn a_plan_is_a_write_too() {
    let mut board = at_work();
    board.0["plans"] = json!({ "t-31": {
        "doing": "Moving", "by": "backend", "at": ago(1),
        "writers": [{ "session_id": SESSION, "by": "backend", "at": ago(1) }, { "session_id": "s-other", "by": "backend", "at": ago(0) }],
    } });
    assert_eq!(board.found()[0].name, "Photos in Storage");
}

#[test]
fn what_is_gone_is_no_project() {
    let mut board = at_work();
    board.0["projects"]["p-1"]["archived_at"] = json!(ago(1));
    assert_eq!(board.found()[0].name, "Photos in Storage");
    board.0["tickets"]["t-31"]["deleted_at"] = json!(ago(1));
    assert_eq!(board.about(), None);

    let mut board = Acme::new();
    board.wrote(Some(SESSION), 31, 5, Some("canceled"));
    board.wrote(None, 30, 5, Some("canceled"));
    assert_eq!(board.about(), None, "nothing is left to count");
}

#[test]
fn tickets_in_no_milestone_are_counted_apart() {
    let mut board = at_work();
    board.ticket(40, "p-1", None, "todo");
    board.wrote(Some(SESSION), 40, 1, Some("in_progress"));
    let project = &board.found()[0];
    let last = project.parts.last().unwrap();
    assert_eq!((&last.id, &last.name, last.counts.total), (&None, &None, 1));
    assert_eq!(project.ticket.as_ref().unwrap().part, 3);
    let all: u64 = project.parts.iter().map(|part| part.counts.total).sum();
    assert_eq!(all, project.counts.total);
}

#[test]
fn a_long_project_leaves_out_what_was_completed_first() {
    let mut board = at_work();
    for n in 4..=40 {
        let id = format!("m-{n}");
        board.milestone(&id, &format!("Step {n}"), n, None);
        board.0["milestones"][&id]["completed_at"] = json!(ago(100));
    }
    let project = &board.found()[0];
    assert_eq!((project.parts.len(), project.before), (24, 16));
    let names: Vec<_> = project
        .parts
        .iter()
        .filter_map(|part| part.name.as_deref())
        .collect();
    assert_eq!(names[..4], ["Cart", "Checkout", "Launch", "Step 20"]);
    assert_eq!(project.ticket.as_ref().unwrap().part, 1);
}

#[test]
fn what_is_known_to_be_its_own_goes_before_what_was_said_to_be() {
    let names = |board: &Acme| -> Vec<String> {
        let found = board.found().into_iter();
        found.map(|project| project.name).collect()
    };
    let (checkout, photos) = ("Checkout in one page", "Photos in Storage");
    // Only said: the last one, as ever.
    let mut board = Acme::new();
    board.wrote(Some(SESSION), 14, 25, Some("in_progress"));
    board.wrote(Some(SESSION), 31, 5, None);
    assert_eq!(names(&board), [photos, checkout]);
    // One write is known to be its own: what others say in its name moves nothing.
    let mut one = board.clone();
    one.known(14);
    assert_eq!(names(&one), [checkout]);
    one.wrote(Some(SESSION), 15, 1, Some("in_progress"));
    assert_eq!(one.on().unwrap().0, "ACME-14");
    // An entry from before the field says it by its turn.
    let mut older = board.clone();
    older.0["tickets"]["t-14"]["activity"][0]["turn_id"] = json!("turn-1");
    assert_eq!(names(&older), [checkout]);
    // And so does a plan.
    let writer = |known: bool| json!({ "session_id": SESSION, "by": "backend", "at": ago(20), "known": known });
    let plan = |known: bool| json!({ "steps": [], "doing": "Coupons", "by": "backend", "at": ago(20), "writers": [writer(known)] });
    board.0["plans"] = json!({ "t-14": plan(false) });
    assert_eq!(names(&board), [photos, checkout]);
    board.0["plans"] = json!({ "t-14": plan(true) });
    assert_eq!(names(&board), [checkout]);
}

#[test]
fn it_is_quiet_when_nothing_changes() {
    let mut board = at_work();
    let later = |board: &Acme, days: i64| {
        let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap() + Duration::days(days);
        let at = (now() + Duration::days(days)).timestamp_millis();
        let about = about(board.found(), today, at).unwrap();
        (about.quiet, about.line, about.pip.is_some())
    };
    let still = "has nothing new in Checkout in one page this week".to_string();
    assert_eq!(
        later(&board, 6),
        (false, "Checkout in one page, 13 of 22".into(), true)
    );
    assert_eq!(later(&board, 8), (true, still, false));
    for n in 14..=22 {
        board.wrote(Some("s-other"), n, 2, Some("done"));
    }
    assert_eq!(
        later(&board, 0),
        (false, "Checkout in one page, 22 of 22".into(), true)
    );
    assert_eq!(
        later(&board, 2),
        (true, "finished Checkout in one page".into(), false)
    );
}

#[test]
fn the_teams_board_is_as_good_as_this_ones() {
    let mut theirs = at_work();
    theirs.wrote(Some(SESSION), 14, 1, None);
    let mut ours = Acme::new();
    ours.wrote(Some(SESSION), 31, 3, None);
    let both = || ours.found().into_iter().chain(theirs.found()).collect();
    let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
    let answer = about(both(), today, now().timestamp_millis()).unwrap();
    assert_eq!(answer.params.project.name, "Checkout in one page");
    assert_eq!(answer.params.more[0].name, "Photos in Storage");
    // What is known on one board goes before what was said on the other.
    ours.known(31);
    let both = ours.found().into_iter().chain(theirs.found()).collect();
    let answer = about(both, today, now().timestamp_millis()).unwrap();
    assert_eq!(answer.params.project.name, "Photos in Storage");
    assert_eq!(
        (answer.params.more.len(), answer.params.project.said),
        (0, false)
    );
}

#[test]
fn an_answer_has_room_in_what_a_widget_may_get() {
    let mut board = at_work();
    let long = "é".repeat(300);
    for p in 1..=9 {
        let id = format!("q-{p}");
        board.0["projects"][&id] = json!({ "id": id, "name": format!("{p} {long}"), "created_at": ago(1), "updated_at": ago(1) });
        for m in 1..=40 {
            let milestone = format!("{id}-{m}");
            board.milestone(&milestone, &format!("{m} {long}"), m, None);
            board.0["milestones"][&milestone]["project_id"] = json!(id);
        }
        board.ticket(100 + p, &id, Some(&format!("{id}-1")), "todo");
        board.name(100 + p, &long);
        board.wrote(Some(SESSION), 100 + p, 1, Some("in_progress"));
    }
    let answer = serde_json::to_vec(&board.about().unwrap()).unwrap();
    assert!(answer.len() <= 32 * 1024, "{} bytes", answer.len());
}
