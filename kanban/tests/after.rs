//! A ticket that comes after others: what a write takes and refuses, what an
//! answer gives, and that it holds nothing back. Engine-free.

mod world;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use iii_kanban::after::{MAX_AFTER, MAX_WAITED_BY, Tied};
use iii_kanban::board::{
    BoardContext, CreateTicketInput, TicketSummary, UpdatePatch, create_ticket, delete_ticket,
    find_ticket, move_ticket, next_at, restore_ticket, summary_of, ticket_view, update_ticket,
};
use iii_kanban::config::KanbanConfig;
use iii_kanban::days::{Calendar, instant, zone};
use iii_kanban::functions::{
    BoardGetInput, TicketListInput, board_view, change_events, ticket_get_view, ticket_list_view,
    ticket_outcome,
};
use iii_kanban::overview::{OverviewInput, overview};
use iii_kanban::store::{Board, BoardStore};
use iii_kanban::working::Moment;
use serde_json::{Value, json};
use world::boards;

const AT: &str = "2026-12-28T12:00:00.000Z";

/// The default columns, and one more that means done.
fn config() -> KanbanConfig {
    let mut config = KanbanConfig::default().to_json();
    let columns = config["columns"].as_array_mut().unwrap();
    columns.push(json!({ "id": "shipped", "label": "Shipped", "stage": "done" }));
    iii_kanban::config::normalize(&config)
}

fn context() -> BoardContext {
    BoardContext::from(&config())
}

fn moment() -> Moment {
    Moment {
        calendar: Calendar::new(instant(AT).unwrap(), zone(None).unwrap()),
        workers: Vec::new(),
        person: Default::default(),
    }
}

struct Env {
    board: Board,
}

impl Env {
    /// KAN-1 to KAN-`count`, "Ticket 1" and so on.
    fn new(count: usize) -> Self {
        let mut env = Self {
            board: Board::empty(),
        };
        for number in 1..=count {
            env.create(&format!("Ticket {number}"), &[]).unwrap();
        }
        env
    }

    fn at(&self) -> String {
        next_at(&self.board, instant(AT).unwrap().timestamp_millis())
    }

    fn create(&mut self, title: &str, after: &[&str]) -> Result<String, String> {
        let input = CreateTicketInput {
            title: title.into(),
            after: Some(owned(after)),
            ..CreateTicketInput::default()
        };
        let at = self.at();
        create_ticket(&mut self.board, &input, &context(), &at).map(|ticket| ticket.key)
    }

    /// Set what `key` comes after; whether that changed anything.
    fn set(&mut self, key: &str, after: &[&str]) -> Result<bool, String> {
        let patch = UpdatePatch {
            after: Some(owned(after)),
            ..UpdatePatch::default()
        };
        self.write(key, patch)
    }

    /// Take some away and add some; whether that changed anything.
    fn edit(&mut self, key: &str, remove: &[&str], add: &[&str]) -> Result<bool, String> {
        self.write(key, edited(remove, add))
    }

    fn write(&mut self, key: &str, patch: UpdatePatch) -> Result<bool, String> {
        let at = self.at();
        let written = update_ticket(&mut self.board, key, &patch, "user", &context(), &at)?;
        Ok(!written.unwrap().changes.is_empty())
    }

    fn move_to(&mut self, key: &str, status: &str) {
        let at = self.at();
        move_ticket(&mut self.board, key, status, None, None, &context(), &at).unwrap();
    }

    fn delete(&mut self, key: &str) {
        let at = self.at();
        delete_ticket(&mut self.board, key, "user", &at).unwrap();
    }

    fn restore(&mut self, key: &str) {
        let at = self.at();
        restore_ticket(&mut self.board, key, "user", &at).unwrap();
    }

    /// Write `after_ids` as a hand would, unchecked.
    fn by_hand(&mut self, key: &str, after: &[&str]) {
        let ids = after.iter().map(|key| self.id(key)).collect();
        let id = self.id(key);
        self.board.tickets.get_mut(&id).unwrap().after_ids = ids;
    }

    /// The id of a key, or the text itself when it names none.
    fn id(&self, key: &str) -> String {
        find_ticket(&self.board, key).map_or_else(|| key.to_string(), |ticket| ticket.id.clone())
    }

    fn get(&self, key: &str) -> Value {
        let ticket = find_ticket(&self.board, key).unwrap();
        let view = ticket_get_view(&self.board, ticket, &config(), &moment());
        serde_json::to_value(view).unwrap()
    }

    fn card(&self, key: &str) -> TicketSummary {
        let ticket = find_ticket(&self.board, key).unwrap();
        summary_of(&self.board, ticket, &context().stages())
    }

    /// The keys `key` comes after, as an answer has them.
    fn after(&self, key: &str) -> Vec<String> {
        keys(&self.get(key)["after"])
    }

    fn waited_by(&self, key: &str) -> Vec<String> {
        keys(&self.get(key)["waited_by"])
    }

    /// The last line of a ticket's activity: from, to.
    fn told(&self, key: &str) -> (Value, Value) {
        let ticket = find_ticket(&self.board, key).unwrap();
        let changes = ticket.activity.last().unwrap().changes.as_ref().unwrap();
        let change = changes.iter().find(|change| change.field == "after");
        let change = change.unwrap();
        (change.from.clone(), change.to.clone())
    }
}

fn edited(remove: &[&str], add: &[&str]) -> UpdatePatch {
    UpdatePatch {
        remove_after: Some(owned(remove)),
        add_after: Some(owned(add)),
        ..UpdatePatch::default()
    }
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| item.to_string()).collect()
}

fn keys(list: &Value) -> Vec<String> {
    let entries = list.as_array().unwrap().iter();
    entries
        .map(|entry| entry["key"].as_str().unwrap().to_string())
        .collect()
}

/* ── setting it ───────────────────────────────────────────────────────── */

#[test]
fn a_ticket_says_what_it_comes_after_in_the_order_it_was_set() {
    let mut env = Env::new(3);
    let key = env.create("Later", &["KAN-3", "kan-1", " KAN-3 "]).unwrap();
    assert_eq!(env.after(&key), ["KAN-3", "KAN-1"], "twice counts once");
    assert_eq!(env.told(&key), (Value::Null, json!(["KAN-3", "KAN-1"])));

    let by_id = env.id("KAN-2");
    assert!(env.set(&key, &["KAN-1", &by_id, "KAN-2"]).unwrap());
    assert_eq!(env.after(&key), ["KAN-1", "KAN-2"], "the whole list");
    let (from, to) = env.told(&key);
    assert_eq!(from, json!(["KAN-3", "KAN-1"]));
    assert_eq!(to, json!(["KAN-1", "KAN-2"]));

    let before = find_ticket(&env.board, &key).unwrap().clone();
    assert!(!env.set(&key, &["KAN-1", "KAN-2"]).unwrap());
    assert_eq!(*find_ticket(&env.board, &key).unwrap(), before);

    assert!(env.set(&key, &[]).unwrap());
    assert!(env.after(&key).is_empty());
    assert_eq!(env.told(&key), (json!(["KAN-1", "KAN-2"]), json!([])));
}

#[test]
fn what_is_refused_says_why_with_the_keys_and_leaves_the_board() {
    let mut env = Env::new(20);
    env.set("KAN-2", &["KAN-1"]).unwrap();
    env.set("KAN-3", &["KAN-2"]).unwrap();
    env.set("KAN-4", &["KAN-3"]).unwrap();
    env.delete("KAN-5");
    let eleven: Vec<String> = (10..=20).map(|n| format!("KAN-{n}")).collect();
    let eleven: Vec<&str> = eleven.iter().map(String::as_str).collect();
    let before = json!(env.board);
    for (after, why) in [
        (
            &["KAN-6", "KAN-99"][..],
            "KAN-1 can't come after KAN-99: there is no such ticket",
        ),
        (&["KAN-5"], "KAN-1 can't come after KAN-5: it is deleted"),
        (&["kan-1"], "KAN-1 can't come after itself"),
        (
            &["KAN-2"],
            "KAN-1 can't come after KAN-2: KAN-2 already comes after KAN-1",
        ),
        (
            &["KAN-4"],
            "KAN-1 can't come after KAN-4: KAN-4 already comes after KAN-1, through KAN-3, KAN-2",
        ),
        (&eleven, "KAN-1 can't come after more than 10 tickets"),
    ] {
        assert_eq!(env.set("KAN-1", after).unwrap_err(), why);
    }
    assert_eq!(
        env.create("New", &["KAN-5"]).unwrap_err(),
        "the new ticket can't come after KAN-5: it is deleted"
    );
    assert_eq!(json!(env.board), before);
    assert!(env.set("KAN-1", &eleven[..MAX_AFTER]).is_ok());
}

/// Only `[]` empties the list: a blank entry is a mistake, not an empty list.
#[test]
fn a_blank_entry_is_refused_and_takes_nothing_away() {
    let mut env = Env::new(4);
    env.set("KAN-4", &["KAN-1", "KAN-2"]).unwrap();
    env.delete("KAN-1");
    let before = json!(env.board);
    for after in [
        &[""][..],
        &["  "],
        &["\t\n", ""],
        &["", "KAN-2"],
        &["KAN-2", " ", "KAN-3"],
        &["KAN-2", "KAN-3", ""],
    ] {
        assert_eq!(
            env.set("KAN-4", after).unwrap_err(),
            "KAN-4 can't come after a ticket without a key",
            "{after:?}"
        );
    }
    assert_eq!(json!(env.board), before);
    assert_eq!(
        env.create("New", &[" "]).unwrap_err(),
        "the new ticket can't come after a ticket without a key"
    );
    assert!(env.set("KAN-4", &[]).unwrap());
    assert!(
        env.card("KAN-4").after_ids.is_empty(),
        "the deleted one too"
    );
}

#[test]
fn some_are_added_last_and_some_taken_away_and_the_others_keep_their_places() {
    let mut env = Env::new(8);
    assert!(
        env.edit("KAN-8", &[], &["KAN-3", "kan-1", "KAN-3"])
            .unwrap()
    );
    assert!(env.edit("KAN-8", &[], &["KAN-1", "KAN-2"]).unwrap());
    assert_eq!(env.after("KAN-8"), ["KAN-3", "KAN-1", "KAN-2"]);
    let (from, to) = env.told("KAN-8");
    assert_eq!(from, json!(["KAN-3", "KAN-1"]));
    assert_eq!(to, json!(["KAN-3", "KAN-1", "KAN-2"]));

    // Both at once, one of them by its id.
    let by_id = env.id("KAN-1");
    assert!(env.edit("KAN-8", &[&by_id], &["KAN-4"]).unwrap());
    assert_eq!(env.after("KAN-8"), ["KAN-3", "KAN-2", "KAN-4"]);

    // With the whole list: that first, then away, then added.
    let all = UpdatePatch {
        after: Some(owned(&["KAN-5", "KAN-6"])),
        ..edited(&["KAN-5"], &["KAN-7", "KAN-6"])
    };
    assert!(env.write("KAN-8", all).unwrap());
    assert_eq!(env.after("KAN-8"), ["KAN-6", "KAN-7"]);

    // What is so already leaves no line and no trace.
    let before = json!(env.board);
    assert!(!env.edit("KAN-8", &[], &["KAN-7", "KAN-6"]).unwrap());
    assert!(!env.edit("KAN-8", &["KAN-1"], &["KAN-6"]).unwrap());
    assert!(!env.edit("KAN-8", &[], &[]).unwrap());
    assert_eq!(json!(env.board), before);
}

#[test]
fn adding_one_is_refused_as_the_whole_list_is() {
    let mut env = Env::new(20);
    env.set("KAN-1", &["KAN-9"]).unwrap();
    env.set("KAN-2", &["KAN-1"]).unwrap();
    env.set("KAN-3", &["KAN-2"]).unwrap();
    env.delete("KAN-5");
    let ten: Vec<String> = (10..=19).map(|n| format!("KAN-{n}")).collect();
    let ten: Vec<&str> = ten.iter().map(String::as_str).collect();
    let before = json!(env.board);
    for (add, why) in [
        (&["KAN-1"][..], "KAN-1 can't come after itself"),
        (&["KAN-5"], "KAN-1 can't come after KAN-5: it is deleted"),
        (
            &["KAN-99"],
            "KAN-1 can't come after KAN-99: there is no such ticket",
        ),
        (
            &["KAN-6", " "],
            "KAN-1 can't come after a ticket without a key",
        ),
        (
            &["KAN-3"],
            "KAN-1 can't come after KAN-3: KAN-3 already comes after KAN-1, through KAN-2",
        ),
        (&ten, "KAN-1 can't come after more than 10 tickets"),
    ] {
        assert_eq!(env.edit("KAN-1", &[], add).unwrap_err(), why);
    }
    assert_eq!(json!(env.board), before);

    // Ten once one of them gives its place; one deleted since takes none.
    env.edit("KAN-1", &["KAN-9"], &ten).unwrap();
    assert!(env.edit("KAN-1", &[], &["KAN-20"]).is_err());
    assert!(!env.edit("KAN-1", &[], &["KAN-10"]).unwrap());
    env.delete("KAN-10");
    env.edit("KAN-1", &[], &["KAN-20"]).unwrap();
    assert_eq!(env.after("KAN-1").len(), MAX_AFTER);
    // Back again it is one of them, the eleventh.
    env.restore("KAN-10");
    assert_eq!(env.after("KAN-1").len(), MAX_AFTER + 1);
}

/// Whoever takes one away may have read the list before it was deleted, or
/// before another write took it out.
#[test]
fn one_deleted_or_out_of_the_list_already_can_be_taken_away() {
    let mut env = Env::new(5);
    env.set("KAN-5", &["KAN-1", "KAN-2", "KAN-3"]).unwrap();
    env.delete("KAN-1");
    env.delete("KAN-2");
    assert!(env.edit("KAN-5", &["KAN-1"], &[]).unwrap());
    assert_eq!(env.told("KAN-5").1, json!(["KAN-2", "KAN-3"]));
    env.restore("KAN-1");
    env.restore("KAN-2");
    assert_eq!(env.after("KAN-5"), ["KAN-2", "KAN-3"], "out of the record");

    env.delete("KAN-4");
    let before = json!(env.board);
    for away in ["KAN-1", "KAN-4", "KAN-5"] {
        assert!(!env.edit("KAN-5", &[away], &[]).unwrap(), "{away}");
    }
    assert_eq!(json!(env.board), before);
}

/// What a hand wrote can be taken away, a ticket that isn't on the board too.
#[test]
fn an_id_that_only_the_list_knows_can_be_taken_away() {
    let mut env = Env::new(2);
    let gone = "00000000-0000-0000-0000-000000000000";
    env.by_hand("KAN-2", &[gone, "KAN-2", "KAN-1", "KAN-1"]);
    assert!(env.edit("KAN-2", &[gone], &[]).unwrap());
    assert!(env.edit("KAN-2", &["kan-2", "KAN-1"], &[]).unwrap());
    assert!(env.card("KAN-2").after_ids.is_empty());
}

/// A mistyped key is told: silence would read as done.
#[test]
fn taking_away_what_names_no_ticket_is_refused() {
    let mut env = Env::new(3);
    env.set("KAN-3", &["KAN-1", "KAN-2"]).unwrap();
    let gone = "00000000-0000-0000-0000-000000000000";
    let before = json!(env.board);
    let blank = "KAN-3 doesn't come after a ticket without a key".to_string();
    let none = |name| format!("KAN-3 doesn't come after {name}: there is no such ticket");
    for (away, why) in [
        (&[""][..], blank.clone()),
        (&["KAN-1", " \t"], blank),
        (&["KAN-99"], none("KAN-99")),
        (&["KAN-1", " KAN-l "], none("KAN-l")),
        (&[gone], none(gone)),
    ] {
        assert_eq!(env.edit("KAN-3", away, &[]).unwrap_err(), why);
        assert_eq!(env.edit("KAN-3", away, &["KAN-1"]).unwrap_err(), why);
    }
    assert_eq!(json!(env.board), before);
}

/// A list as long as a caller likes costs no more than the first of it that is refused.
#[test]
fn a_huge_list_is_refused_at_once() {
    let mut env = Env::new(30);
    let same = vec!["KAN-2"; 200_000];
    let started = std::time::Instant::now();
    env.set("KAN-1", &same).unwrap();
    assert_eq!(env.after("KAN-1"), ["KAN-2"]);
    let unknown: Vec<String> = (0..200_000).map(|n| format!("KAN-{}", n + 2)).collect();
    let unknown: Vec<&str> = unknown.iter().map(String::as_str).collect();
    assert!(
        env.set("KAN-1", &unknown)
            .unwrap_err()
            .ends_with("than 10 tickets")
    );
    assert!(env.edit("KAN-1", &unknown[1..], &[]).is_err());
    assert!(!env.edit("KAN-1", &vec!["KAN-3"; 200_000], &same).unwrap());
    assert!(env.edit("KAN-1", &[], &unknown).is_err());
    assert_eq!(env.after("KAN-1"), ["KAN-2"]);
    assert!(started.elapsed().as_secs() < 5);
}

#[test]
fn a_long_way_round_is_told_in_short() {
    let mut env = Env::new(8);
    for number in 2..=8 {
        let before = format!("KAN-{}", number - 1);
        env.set(&format!("KAN-{number}"), &[&before]).unwrap();
    }
    assert_eq!(
        env.set("KAN-1", &["KAN-8"]).unwrap_err(),
        "KAN-1 can't come after KAN-8: KAN-8 already comes after KAN-1, through KAN-7, KAN-6, KAN-5 and 3 more"
    );
}

/* ── what it says while the others change ─────────────────────────────── */

#[test]
fn it_waits_while_one_is_neither_done_nor_canceled() {
    let mut env = Env::new(2);
    env.set("KAN-2", &["KAN-1"]).unwrap();
    for (status, stage, done) in [
        ("todo", "todo", false),
        ("in_progress", "doing", false),
        ("in_review", "review", false),
        ("done", "done", true),
        ("shipped", "done", true),
        ("backlog", "todo", false),
        ("canceled", "canceled", true),
    ] {
        env.move_to("KAN-1", status);
        let id = env.id("KAN-1");
        let whole = json!({ "id": id, "key": "KAN-1", "title": "Ticket 1", "done": done, "status": status, "stage": stage });
        assert_eq!(env.get("KAN-2")["after"], json!([whole]), "{status}");
        let card = json!({ "id": id, "key": "KAN-1", "title": "Ticket 1", "done": done });
        assert_eq!(json!(env.card("KAN-2").after), json!([card]), "{status}");
        assert_eq!(env.waited_by("KAN-1"), ["KAN-2"]);
    }
}

#[test]
fn one_deleted_is_as_if_it_were_not_there_until_it_is_restored() {
    let mut env = Env::new(4);
    env.set("KAN-4", &["KAN-1", "KAN-2"]).unwrap();
    env.delete("KAN-1");
    assert_eq!(env.after("KAN-4"), ["KAN-2"]);
    assert_eq!(
        env.card("KAN-4").after_ids,
        [env.id("KAN-1"), env.id("KAN-2")]
    );

    // The list a person sees, sent as it is: nothing changes.
    assert!(!env.set("KAN-4", &["KAN-2"]).unwrap());
    // With another one: the deleted one, which nobody saw, isn't lost.
    env.set("KAN-4", &["KAN-2", "KAN-3"]).unwrap();
    assert_eq!(env.after("KAN-4"), ["KAN-2", "KAN-3"]);
    env.restore("KAN-1");
    assert_eq!(env.after("KAN-4"), ["KAN-1", "KAN-2", "KAN-3"]);

    // Wherever it is in the list: what is seen is as it was, so nothing changes.
    env.delete("KAN-2");
    assert!(!env.set("KAN-4", &["KAN-1", "KAN-3"]).unwrap());
    env.restore("KAN-2");
    assert_eq!(env.after("KAN-4"), ["KAN-1", "KAN-2", "KAN-3"]);

    // An empty list takes away what isn't seen too.
    env.delete("KAN-1");
    env.set("KAN-4", &[]).unwrap();
    env.restore("KAN-1");
    assert!(env.after("KAN-4").is_empty());

    // One that waits and is deleted waits no more.
    env.set("KAN-4", &["KAN-1"]).unwrap();
    env.delete("KAN-4");
    assert!(env.waited_by("KAN-1").is_empty());
    env.restore("KAN-4");
    assert_eq!(env.waited_by("KAN-1"), ["KAN-4"]);
}

/// A deleted ticket stands in nobody's way, so another may be put where it
/// closes a circle; coming back, it gives way.
#[test]
fn a_ticket_that_comes_back_closes_no_circle() {
    let mut env = Env::new(4);
    env.set("KAN-3", &["KAN-2"]).unwrap();
    env.set("KAN-2", &["KAN-4", "KAN-1"]).unwrap();
    env.delete("KAN-2");
    env.set("KAN-1", &["KAN-3"]).unwrap();
    env.restore("KAN-2");
    assert_eq!(env.after("KAN-2"), ["KAN-4"]);
    assert_eq!(env.after("KAN-3"), ["KAN-2"]);
    assert_eq!(env.after("KAN-1"), ["KAN-3"]);
    let ticket = find_ticket(&env.board, "KAN-2").unwrap();
    let kinds: Vec<&str> = ticket.activity.iter().map(|a| a.kind.as_str()).collect();
    assert_eq!(
        kinds[kinds.len() - 2..],
        ["ticket.updated", "ticket.restored"]
    );
    let told = &ticket.activity[kinds.len() - 2].changes.as_ref().unwrap()[0];
    assert_eq!(told.field, "after");
    assert_eq!(
        (&told.from, &told.to),
        (&json!(["KAN-4", "KAN-1"]), &json!(["KAN-4"]))
    );
}

/* ── a board edited by hand ───────────────────────────────────────────── */

#[test]
fn a_board_edited_by_hand_loops_nowhere_and_loses_nothing() {
    let mut env = Env::new(5);
    let gone = "00000000-0000-0000-0000-000000000000";
    env.by_hand("KAN-1", &["KAN-2", "KAN-1", gone, "KAN-2"]);
    env.by_hand("KAN-2", &["KAN-3"]);
    env.by_hand("KAN-3", &["KAN-1"]);
    assert_eq!(env.after("KAN-1"), ["KAN-2"], "neither itself nor twice");
    assert_eq!(env.waited_by("KAN-1"), ["KAN-3"]);

    // The circle doesn't stop another ticket, nor its own from being edited.
    env.set("KAN-4", &["KAN-1"]).unwrap();
    let edit = UpdatePatch {
        title: Some("Another name".into()),
        ..UpdatePatch::default()
    };
    let at = env.at();
    update_ticket(&mut env.board, "KAN-1", &edit, "user", &context(), &at).unwrap();
    env.set("KAN-1", &["KAN-2", "KAN-5"]).unwrap();
    assert_eq!(env.after("KAN-1"), ["KAN-2", "KAN-5"]);
    assert!(env.card("KAN-1").after_ids.contains(&gone.to_string()));
    assert!(env.set("KAN-5", &["KAN-3"]).is_err());
    env.delete("KAN-2");
    env.restore("KAN-2");
    env.set("KAN-1", &[]).unwrap();
    assert!(env.after("KAN-1").is_empty());

    // More than a write takes: one can always be taken away.
    let mut env = Env::new(13);
    let twelve: Vec<String> = (2..=13).map(|n| format!("KAN-{n}")).collect();
    let twelve: Vec<&str> = twelve.iter().map(String::as_str).collect();
    env.by_hand("KAN-1", &twelve);
    assert!(env.set("KAN-1", &twelve[1..]).unwrap());
    assert_eq!(env.after("KAN-1").len(), 11);
}

/// 5,000 in a row, and a circle of them.
#[test]
fn a_chain_of_the_whole_board_is_walked_once() {
    let raw = world::big(4, 5000);
    let mut board: Board = serde_json::from_value(raw).unwrap();
    for number in 2..=5000 {
        let before = format!("t-{}", number - 1);
        let ticket = board.tickets.get_mut(&format!("t-{number}")).unwrap();
        ticket.after_ids = vec![before];
    }
    let mut env = Env { board };
    let started = std::time::Instant::now();
    let refused = env.set("KAN-1", &["KAN-5000"]).unwrap_err();
    assert!(refused.ends_with("KAN-4997 and 4995 more"), "{refused}");
    env.by_hand("KAN-1", &["KAN-5000"]);
    env.set("KAN-7", &["KAN-3"]).unwrap_err();
    env.delete("KAN-9");
    env.restore("KAN-9");
    assert!(started.elapsed().as_secs() < 5);
}

/* ── answers ──────────────────────────────────────────────────────────── */

/// The page of a ticket knows by these that the worker has them.
#[test]
fn a_ticket_read_alone_always_has_both_lists() {
    let mut env = Env::new(1);
    let ticket = env.get("KAN-1");
    assert_eq!(ticket["after"], json!([]));
    assert_eq!(ticket["waited_by"], json!([]));
    assert!(ticket.get("waited_by_total").is_none());

    for number in 0..MAX_WAITED_BY + 3 {
        env.create(&format!("Waits {number}"), &["KAN-1"]).unwrap();
    }
    env.move_to("KAN-2", "done");
    let ticket = env.get("KAN-1");
    let waiting = ticket["waited_by"].as_array().unwrap();
    assert_eq!(waiting.len(), MAX_WAITED_BY);
    assert_eq!(ticket["waited_by_total"], 53);
    let first = json!({ "id": env.id("KAN-2"), "key": "KAN-2", "title": "Waits 0", "done": true, "status": "done", "stage": "done" });
    assert_eq!(waiting[0], first);
    assert_eq!(waiting[1]["stage"], "todo");
}

/// Cards, lists and a milestone's tickets have it where there is something to
/// say, and are what they were where there isn't.
#[test]
fn rows_say_it_only_where_there_is_something_to_say() {
    let now = instant("2026-12-15T14:26:00.000Z").unwrap();
    let mut board = boards::board(now);
    let config = boards::config();
    let moment = Moment {
        calendar: Calendar::new(now, zone(None).unwrap()),
        workers: Vec::new(),
        person: Default::default(),
    };
    let long = "A title of many words ".repeat(20);
    let id = |board: &Board, key: &str| find_ticket(board, key).unwrap().id.clone();
    let first = id(&board, "KAN-58");
    board.tickets.get_mut(&first).unwrap().title = long.clone();

    let read = board_view(&board, &config, &BoardGetInput::default(), &moment);
    let read = serde_json::to_value(read).unwrap();
    let input = TicketListInput::default();
    let list = ticket_list_view(&board, &config, &input, &moment).unwrap();
    let list = serde_json::to_value(list).unwrap();
    let columns = read["columns"].as_array().unwrap().iter();
    let rows: Vec<&Value> = columns
        .flat_map(|column| column["tickets"].as_array().unwrap())
        .collect();
    assert_eq!(rows.len(), list["tickets"].as_array().unwrap().len());
    for row in rows.into_iter().chain(list["tickets"].as_array().unwrap()) {
        match row["key"].as_str().unwrap() {
            "KAN-67" => {
                let entry = json!({ "id": first, "key": "KAN-58", "title": long, "done": false });
                assert_eq!(row["after"], json!([entry]));
                assert_eq!(row["after_ids"], json!([first]));
            }
            "KAN-73" => assert_eq!(keys(&row["after"]), ["KAN-70", "KAN-72"]),
            key => {
                assert!(row.get("after").is_none(), "{key}");
                assert!(row.get("after_ids").is_none(), "{key}");
            }
        }
    }

    let answer = overview(&board, &config, &OverviewInput::default(), &moment).unwrap();
    let steps = answer.projects.iter().flat_map(|p| &p.milestones);
    let blocks: Vec<_> = steps
        .flat_map(|step| step.tickets.iter().flatten())
        .collect();
    let block = |key: &str| *blocks.iter().find(|block| block.key == key).unwrap();
    let before = &block("KAN-67").after[0];
    assert_eq!((before.key.as_str(), before.done), ("KAN-58", false));
    assert_eq!((&before.status, &before.stage), (&None, &None));
    assert_eq!(before.title.chars().count(), 121, "cut as the block's own");
    assert_eq!(block("KAN-73").after.len(), 2);
    let plain = serde_json::to_value(block("KAN-58")).unwrap();
    assert!(plain.get("after").is_none());
}

/// Nothing is held back: whatever isn't `after` itself is what it was.
#[test]
fn it_changes_no_order_no_agent_no_pace_and_no_day() {
    let now = instant("2026-12-15T14:26:00.000Z").unwrap();
    let config = boards::config();
    let moment = Moment {
        calendar: Calendar::new(now, zone(None).unwrap()),
        workers: Vec::new(),
        person: Default::default(),
    };
    fn without(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("after");
                map.remove("after_ids");
                map.values_mut().for_each(without);
            }
            Value::Array(list) => list.iter_mut().for_each(without),
            _ => {}
        }
    }
    let answers = |board: &Board| {
        let all = OverviewInput::default();
        let one = OverviewInput {
            project: Some("Webhooks v2".into()),
            ..OverviewInput::default()
        };
        let mut answers = json!([
            overview(board, &config, &all, &moment).unwrap(),
            overview(board, &config, &one, &moment).unwrap(),
            board_view(board, &config, &BoardGetInput::default(), &moment),
            format!("{:?}", iii_kanban::dispatch::plan(board, &config.dispatch)),
        ]);
        without(&mut answers);
        answers
    };
    let mut board = boards::board(now);
    let ids: Vec<String> = board.tickets.keys().cloned().collect();
    for id in &ids {
        board.tickets.get_mut(id).unwrap().after_ids = Vec::new();
    }
    let plain = answers(&board);
    // Every ticket after the three before it.
    for (index, id) in ids.iter().enumerate() {
        board.tickets.get_mut(id).unwrap().after_ids = ids[index.saturating_sub(3)..index].to_vec();
    }
    assert!(answers(&board) == plain, "something else changed");
}

/* ── a screen that is open ────────────────────────────────────────────── */

/// What a screen keeps: the cards it read, and the newest it heard of each
/// ticket. It reads nothing again.
#[derive(Default)]
struct Screen {
    cards: HashMap<String, TicketSummary>,
}

impl Screen {
    fn read(board: &Board) -> Self {
        let stages = context().stages();
        let live = board.tickets.values().filter(|t| t.deleted_at.is_none());
        let cards = live.map(|ticket| (ticket.id.clone(), summary_of(board, ticket, &stages)));
        Self {
            cards: cards.collect(),
        }
    }

    /// An event: the card of the ticket that changed, unless a newer one came first.
    fn hears(&mut self, card: TicketSummary) {
        let known = self.cards.get(&card.id);
        if known.is_none_or(|known| known.updated_at < card.updated_at) {
            self.cards.insert(card.id.clone(), card);
        }
    }

    /// The rule of the screens: by `after_ids`, each as last heard of, else as
    /// the card itself says, without the deleted ones.
    fn after(&self, card: &TicketSummary) -> Vec<Tied> {
        let stages = context().stages();
        let heard = |id: &String| match self.cards.get(id) {
            Some(known) if known.deleted_at.is_some() => None,
            Some(known) => Some(Tied {
                id: known.id.clone(),
                key: known.key.clone(),
                title: known.title.clone(),
                done: !stages.of(&known.status).is_open(),
                status: None,
                stage: None,
            }),
            None => card.after.iter().find(|tied| tied.id == *id).cloned(),
        };
        card.after_ids.iter().filter_map(heard).collect()
    }
}

/// Whatever happens to the others, and in whatever order the events come, the
/// events of the tickets that changed are all a screen needs.
#[test]
fn a_screen_is_right_by_the_events_alone() {
    let mut seed = 7_u64;
    let mut pick = |below: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    for round in 0..40 {
        let mut env = Env::new(8);
        for number in 1..=8 {
            let before = format!("KAN-{}", pick(8) + 1);
            let _ = env.set(&format!("KAN-{number}"), &[&before]);
        }
        env.delete("KAN-3");
        let mut screen = Screen::read(&env.board);
        let mut events = Vec::new();
        for _ in 0..60 {
            let key = format!("KAN-{}", pick(8) + 1);
            let before = find_ticket(&env.board, &key).cloned();
            match pick(6) {
                0 => env.delete(&key),
                1 | 2 => env.restore(&key),
                3 if before.as_ref().unwrap().deleted_at.is_none() => {
                    let to = ["todo", "done", "shipped", "canceled", "in_review"][pick(5)];
                    env.move_to(&key, to);
                }
                4 => {
                    let patch = UpdatePatch {
                        title: Some(format!("Name {}", pick(1000))),
                        ..UpdatePatch::default()
                    };
                    let at = env.at();
                    let board = &mut env.board;
                    update_ticket(board, &key, &patch, "user", &context(), &at).unwrap();
                }
                _ => {
                    let list: Vec<String> = (0..pick(4))
                        .map(|_| format!("KAN-{}", pick(8) + 1))
                        .collect();
                    let list: Vec<&str> = list.iter().map(String::as_str).collect();
                    let _ = env.set(&key, &list);
                }
            }
            let after = find_ticket(&env.board, &key).cloned();
            let outcome = ticket_outcome(&env.board, &context(), before, after, &[]);
            assert!(
                outcome.tickets.len() <= 1,
                "no event for the ones that wait"
            );
            let at = &outcome.result.as_ref().unwrap().ticket.updated_at;
            events.extend(change_events(
                &env.board,
                "ticket.updated",
                &outcome.tickets,
                None,
                at,
            ));
        }
        // They come out of order, and as a screen asks for them.
        for index in (1..events.len()).rev() {
            events.swap(index, pick(index + 1));
        }
        for event in &events {
            let card = serde_json::to_value(event.ticket.summarized()).unwrap();
            screen.hears(serde_json::from_value(card).unwrap());
        }
        for ticket in env.board.tickets.values() {
            if ticket.deleted_at.is_none() {
                let card = &screen.cards[&ticket.id];
                let fresh = env.card(&ticket.key);
                assert_eq!(
                    screen.after(card),
                    fresh.after,
                    "round {round}, {}",
                    ticket.key
                );
            }
        }
    }
}

/// The page of a ticket keeps `waited_by` by the same events: `after_ids` of
/// the ticket that changed says whether it waits for this one.
#[test]
fn the_card_of_a_ticket_says_whether_it_waits_for_another() {
    let mut env = Env::new(2);
    env.set("KAN-2", &["KAN-1"]).unwrap();
    env.delete("KAN-1");
    let view = ticket_view(
        &env.board,
        find_ticket(&env.board, "KAN-2").unwrap(),
        &context(),
    );
    let event = change_events(&env.board, "ticket.updated", &[view], None, AT).remove(0);
    let card = serde_json::to_value(event.ticket.summarized()).unwrap();
    assert_eq!(card["after_ids"], json!([env.id("KAN-1")]));
    assert!(card.get("after").is_none());
}

/* ── the file ─────────────────────────────────────────────────────────── */

fn store(dir: &std::path::Path) -> Arc<BoardStore> {
    let config = KanbanConfig {
        data_path: dir.display().to_string(),
        ..config()
    };
    Arc::new(BoardStore::new(Arc::new(RwLock::new(config))))
}

/// Each writer puts its ticket after the other's: one of the two is refused,
/// whichever comes second, and a worker started after them reads what stood.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_writers_at_once_close_no_circle() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let shared = store(dir.path());
        let made = shared.update(|board, _| {
            *board = Env::new(2).board;
            Ok(())
        });
        made.await.unwrap();
        let write = |key: &'static str, before: &'static str| {
            let shared = shared.clone();
            tokio::spawn(async move {
                let patch = UpdatePatch {
                    after: Some(owned(&[before])),
                    ..UpdatePatch::default()
                };
                let write = |board: &mut Board, _: &KanbanConfig| {
                    update_ticket(board, key, &patch, "user", &context(), AT)?;
                    Ok(())
                };
                shared.update(write).await
            })
        };
        let (one, two) = tokio::join!(write("KAN-1", "KAN-2"), write("KAN-2", "KAN-1"));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");

        let restarted = store(dir.path()).read().await.unwrap();
        let lists = restarted.tickets.values().map(|t| t.after_ids.len());
        assert_eq!(lists.sum::<usize>(), 1);
    }
}

/// A person takes one away while an agent adds another: both stand, whichever
/// comes first, and neither write knew of the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_who_adds_and_one_who_takes_away_undo_nothing_of_each_other() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let shared = store(dir.path());
        let made = shared.update(|board, _| {
            let mut env = Env::new(4);
            env.set("KAN-4", &["KAN-1", "KAN-2"]).unwrap();
            *board = env.board;
            Ok(())
        });
        made.await.unwrap();
        let write = |remove: &'static [&'static str], add: &'static [&'static str]| {
            let shared = shared.clone();
            tokio::spawn(async move {
                let patch = edited(remove, add);
                let write = |board: &mut Board, _: &KanbanConfig| {
                    update_ticket(board, "KAN-4", &patch, "user", &context(), AT)?;
                    Ok(())
                };
                shared.update(write).await
            })
        };
        let (one, two) = tokio::join!(write(&["KAN-1"], &[]), write(&[], &["KAN-3"]));
        one.unwrap().unwrap();
        two.unwrap().unwrap();

        let board = Env {
            board: store(dir.path()).read().await.unwrap(),
        };
        assert_eq!(board.after("KAN-4"), ["KAN-2", "KAN-3"]);
    }
}

/// The file has the list only on a ticket that has one, in version 4: a worker
/// from before finds a field it doesn't know, and keeps it.
#[tokio::test]
async fn the_file_stays_version_4_and_says_it_only_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let write = |board: &mut Board, _: &KanbanConfig| {
        let mut env = Env::new(2);
        env.set("KAN-2", &["KAN-1"]).unwrap();
        *board = env.board;
        Ok(())
    };
    store(dir.path()).update(write).await.unwrap();
    let raw = std::fs::read_to_string(dir.path().join("board.json")).unwrap();
    let file: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(file["version"], 4);
    assert_eq!(raw.matches("\"after_ids\"").count(), 1);
}
