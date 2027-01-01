use super::super::failure::Kind;
use super::*;
use serde_json::json;

/// What follows from messages, in short: `m1` is the first message sent.
#[derive(Default)]
struct Told {
    turns: Turns,
    sent: Vec<String>,
    all: Vec<String>,
}

impl Told {
    fn name(&self, uuid: &str) -> String {
        let at = self.sent.iter().position(|own| own == uuid);
        at.map_or(uuid.into(), |at| format!("m{}", at + 1))
    }

    fn id(&self, id: &Id) -> String {
        match id {
            Id::Message(uuid) => self.name(uuid),
            Id::Own(n) => format!("own{n}"),
        }
    }

    fn take(&mut self, steps: Vec<Step>) {
        for step in steps {
            let told = match step {
                Step::Began(id) => format!("{} begins", self.id(&id)),
                Step::Said(id) => format!("{} says", self.id(&id)),
                Step::Read(uuid) => format!("{} read", self.name(&uuid)),
                Step::Unread(uuid) => format!("{} unread", self.name(&uuid)),
                Step::Again { attempt, of, .. } => format!("again {attempt} of {of}"),
                Step::Ended(id, End::Done) => format!("{} done", self.id(&id)),
                Step::Ended(id, End::Stopped { by_person }) => {
                    let who = if by_person { "the person" } else { "Claude" };
                    format!("{} stopped by {who}", self.id(&id))
                }
                Step::Ended(id, End::Failed(why)) => {
                    format!("{} failed: {:?}", self.id(&id), why.kind)
                }
            };
            if self.all.last() != Some(&told) {
                self.all.push(told);
            }
        }
    }

    fn send(&mut self, uuid: &str) -> &mut Self {
        self.sent.push(uuid.into());
        self.turns.sent(uuid);
        self
    }

    fn steer(&mut self, uuid: &str) -> &mut Self {
        self.sent.push(uuid.into());
        self.turns.steered(uuid);
        self
    }

    fn hear(&mut self, message: Value) -> &mut Self {
        let steps = self.turns.read(&message);
        self.take(steps);
        self
    }

    fn life(&mut self, uuid: &str, state: &str) -> &mut Self {
        self.hear(json!({ "type": "command_lifecycle", "command_uuid": uuid, "state": state }))
    }

    fn reply(&mut self) -> &mut Self {
        self.hear(json!({ "type": "assistant", "parent_tool_use_id": null }))
    }

    fn done(&mut self, uuids: Value) -> &mut Self {
        self.hear(
            json!({ "type": "result", "subtype": "success", "is_error": false,
            "num_turns": 1, "result": "ok", "terminal_reason": "completed",
            "user_message_uuids": uuids }),
        )
    }

    /// A turn on `a` that runs.
    fn running() -> Self {
        let mut told = Self::default();
        told.send("a")
            .life("a", "queued")
            .life("a", "started")
            .reply();
        assert_eq!(told.all, ["m1 begins", "m1 says"]);
        told.all.clear();
        told
    }
}

/// A recorded conversation; `steers` are the messages sent into a turn.
fn recorded(lines: &str, steers: &[&str]) -> Vec<String> {
    let mut told = Told::default();
    for line in lines.lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        match line["sent"].as_str() {
            Some(uuid) if steers.contains(&uuid) => told.steer(uuid),
            Some(uuid) => told.send(uuid),
            None => told.hear(line),
        };
    }
    assert!(!told.turns.running(), "{:?}", told.turns);
    told.all
}

macro_rules! recording {
    ($name:literal) => {
        include_str!(concat!("../../../tests/fixtures/link/", $name, ".ndjson"))
    };
}

// Prevents: the report of a background task, which Claude writes by itself,
// taken for the answer to the message sent meanwhile.
#[test]
fn a_turn_of_claudes_own_is_no_answer_to_a_waiting_message() {
    assert_eq!(
        recorded(recording!("wake_before_message"), &[]),
        [
            "m1 begins",
            "m1 says",
            "m1 done",
            "own1 begins",
            "own1 says",
            "own1 done",
            "m2 begins",
            "m2 says",
            "m2 done",
            "own2 begins",
            "own2 says",
            "own2 done",
            "m3 begins",
            "m3 says",
            "m3 done",
            "m4 begins",
            "m4 says",
            "m4 done",
        ]
    );
    assert_eq!(
        recorded(recording!("other_session_first"), &[]),
        [
            "m1 begins",
            "m1 says",
            "m1 done",
            "own1 begins",
            "own1 says",
            "own1 done",
            "m2 begins",
            "m2 says",
            "m2 done",
        ]
    );
    assert_eq!(
        recorded(recording!("monitor_wake"), &[]),
        [
            "m1 begins",
            "m1 says",
            "m1 done",
            "own1 begins",
            "own1 says",
            "own1 done"
        ]
    );
}

#[test]
fn a_version_that_names_nothing_goes_by_the_order() {
    let two = recorded(recording!("two_turns_old"), &[]);
    let both = [
        "m1 begins",
        "m1 says",
        "m1 done",
        "m2 begins",
        "m2 says",
        "m2 done",
    ];
    assert_eq!(two, both);
    let wake = recorded(recording!("wake_old"), &[]);
    let own = ["own1 begins", "own1 says", "own1 done"];
    assert_eq!(wake, [&both[..3], &own[..], &both[3..]].concat());
    // Such a version cuts the answer short for a message sent into it.
    assert_eq!(
        recorded(recording!("steer_old"), &["message-2"]),
        ["m1 begins", "m1 says", "m2 read", "m1 says", "m1 done"]
    );
}

#[test]
fn a_failure_marked_as_success_is_one() {
    let busy = recorded(recording!("busy"), &[]);
    assert_eq!(busy.first().unwrap(), "m1 begins");
    assert!(busy.contains(&"again 2 of 10".to_string()), "{busy:?}");
    assert_eq!(
        busy.last().unwrap(),
        &format!("m1 failed: {:?}", Kind::Busy)
    );
    let signed_out = recorded(recording!("signed_out"), &[]);
    let failed = format!("m1 failed: {:?}", Kind::SignIn);
    assert_eq!(
        signed_out,
        [
            "m1 begins",
            "m1 says",
            &failed,
            "m2 begins",
            "m2 says",
            "m2 done"
        ]
    );
}

// Prevents: a message sent into a turn that is lost, because the turn was
// over before Claude read it.
#[test]
fn a_turn_stays_open_until_a_message_sent_into_it_is_read() {
    let mut told = Told::running();
    told.steer("b").life("b", "queued").done(json!(["a"]));
    assert_eq!(
        told.all,
        ["m1 says"],
        "the answer is there, the turn goes on"
    );
    told.life("b", "started").reply().done(json!(["b"]));
    assert_eq!(told.all, ["m1 says", "m2 read", "m1 says", "m1 done"]);
}

#[test]
fn a_message_claude_never_read_is_given_back() {
    // `completed` alone does not say that it was read.
    let mut told = Told::running();
    told.steer("b").done(json!(["a"])).life("b", "completed");
    assert_eq!(told.all, ["m1 says", "m2 unread", "m1 done"]);

    let mut told = Told::default();
    told.send("a").life("a", "queued").life("a", "refused");
    assert_eq!(told.all, ["m1 unread"]);
    assert!(!told.turns.running());
}

// Prevents: a message answered twice: sent again after a failure, though
// Claude Code still has it and reads it next.
#[test]
fn after_a_failure_the_message_is_still_claudes() {
    let mut told = Told::running();
    told.steer("b").hear(
        json!({ "type": "result", "subtype": "success", "is_error": true,
        "api_error_status": 529, "result": "Overloaded", "user_message_uuids": ["a"] }),
    );
    assert_eq!(told.all, ["m1 says"]);
    told.life("b", "started").reply().done(json!(["b"]));
    assert_eq!(told.all.last().unwrap(), "m1 done");
}

#[test]
fn a_steer_after_stop_gets_its_own_answer() {
    let mut told = Told::default();
    told.send("a").life("a", "queued").turns.stop();
    told.steer("b").life("a", "cancelled");
    assert!(!told.turns.stopping());
    told.life("b", "started")
        .reply()
        .done(json!(["b"]))
        .life("b", "completed");
    assert_eq!(told.all, ["m1 unread", "m2 begins", "m2 says", "m2 done"]);
    assert!(!told.turns.running());
}

#[test]
fn stop_says_who_and_gives_back_the_rest() {
    let aborted = || {
        json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
            "terminal_reason": "aborted_tools", "num_turns": 1 })
    };
    let mut told = Told::running();
    told.steer("b");
    told.turns.stop();
    told.hear(aborted());
    assert_eq!(
        told.all,
        ["m1 says", "m2 unread", "m1 stopped by the person"]
    );
    // One sent while it stops is none of the stopped turn's.
    let mut late = Told::running();
    late.turns.stop();
    late.steer("b").hear(aborted());
    late.life("b", "started").done(json!(["b"]));
    assert_eq!(
        late.all,
        [
            "m1 says",
            "m1 stopped by the person",
            "m2 begins",
            "m2 says",
            "m2 done"
        ]
    );
    // The next one is not stopped by an old press.
    told.all.clear();
    told.send("c").life("c", "started").done(json!(["c"]));
    assert_eq!(told.all, ["m3 begins", "m3 says", "m3 done"]);

    let mut told = Told::running();
    told.hear(aborted());
    assert_eq!(told.all, ["m1 says", "m1 stopped by Claude"]);

    // Pressed as the answer was ready: it counts, as the person saw no end.
    let mut told = Told::running();
    told.turns.stop();
    told.done(json!(["a"]));
    assert_eq!(told.all, ["m1 says", "m1 stopped by the person"]);

    // Pressed before Claude began it.
    let mut told = Told::default();
    told.send("a").turns.stop();
    told.life("a", "cancelled").send("b");
    told.life("b", "started").done(json!(["b"]));
    assert_eq!(told.all, ["m1 unread", "m2 begins", "m2 says", "m2 done"]);

    let mut told = Told::default();
    told.turns.stop();
    told.send("a").life("a", "started").done(json!(["a"]));
    assert_eq!(told.all.last().unwrap(), "m1 done", "nothing ran to stop");
}

// Prevents: a turn that never ends, when the person's answer to a card ends it
// after Claude read a message sent into it.
#[test]
fn a_turn_a_card_ends_is_over_with_every_message_it_read() {
    let aborted = || {
        json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
            "terminal_reason": "aborted_tools", "num_turns": 1 })
    };
    let mut told = Told::running();
    told.steer("b").life("b", "started");
    told.turns.cut_short();
    told.hear(aborted());
    assert_eq!(told.all, ["m2 read", "m1 says", "m1 stopped by Claude"]);
    assert!(!told.turns.running());

    // One it had not read is read next, and the turn goes on with it.
    let mut told = Told::running();
    told.steer("b");
    told.turns.cut_short();
    told.hear(aborted());
    assert!(told.turns.running());
    told.life("b", "started").reply().done(json!(["b"]));
    assert_eq!(told.all.last().unwrap(), "m1 done");
    // Or never, and the turn is over.
    let mut told = Told::running();
    told.steer("b");
    told.turns.cut_short();
    told.hear(aborted()).life("b", "cancelled");
    assert_eq!(told.all, ["m1 says", "m2 unread", "m1 stopped by Claude"]);
}

#[test]
fn a_message_taken_up_in_claudes_own_turn_gets_its_answer() {
    let mut told = Told::default();
    told.send("a").life("a", "queued").reply();
    told.steer("b").life("a", "started").reply();
    told.life("b", "started").done(json!(["a", "b"]));
    assert_eq!(
        told.all,
        [
            "own1 begins",
            "own1 says",
            "own1 done",
            "m1 begins",
            "m1 says",
            "m2 read",
            "m1 says",
            "m1 done",
        ]
    );
}

#[test]
fn a_result_of_another_turn_ends_nothing() {
    let mut told = Told::running();
    let other = json!({ "type": "result", "subtype": "success", "is_error": false,
        "num_turns": 0, "result": "", "origin": { "kind": "task-notification" } });
    told.hear(other.clone()).done(json!(["x"]));
    assert!(told.all.is_empty(), "{:?}", told.all);
    told.done(json!(["a"])).hear(other);
    assert_eq!(
        told.all,
        ["m1 says", "m1 done"],
        "and begins none when empty"
    );
}

#[test]
fn a_sub_agent_neither_begins_nor_ends_a_turn() {
    let mut told = Told::default();
    let child = json!({ "type": "assistant", "parent_tool_use_id": "toolu_1" });
    told.hear(child);
    assert!(told.all.is_empty() && !told.turns.running());
}

#[test]
fn a_session_that_fails_before_it_reads_fails_the_message() {
    let mut told = Told::default();
    told.send("a").life("a", "queued");
    told.hear(
        json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
        "num_turns": 0, "errors": ["No conversation found"] }),
    );
    assert_eq!(told.all, ["m1 begins", "m1 says", "m1 failed: Other"]);
}

// Prevents: a message behind a long command that nobody makes room for.
#[test]
fn a_message_sent_before_the_turn_begins_waits_too() {
    let mut told = Told::default();
    told.send("a");
    assert!(!told.turns.unread());
    told.steer("b");
    assert!(told.turns.unread());
}

#[test]
fn a_claude_that_is_gone_ends_what_ran_and_gives_back_what_waited() {
    let mut told = Told::running();
    told.steer("b");
    let steps = told.turns.gone();
    told.take(steps);
    assert_eq!(told.all, ["m2 unread", "m1 failed: Gone"]);

    // The answer was there already.
    let mut told = Told::running();
    told.steer("b").done(json!(["a"]));
    let steps = told.turns.gone();
    told.take(steps);
    assert_eq!(told.all, ["m1 says", "m2 unread", "m1 done"]);

    let mut told = Told::default();
    told.send("a").steer("b");
    let steps = told.turns.gone();
    told.take(steps);
    assert_eq!(told.all, ["m1 unread", "m2 unread"]);
}

#[test]
fn stop_counts_while_an_end_waits_for_a_steer() {
    for gone in [false, true] {
        let mut told = Told::running();
        told.steer("b").done(json!(["a"]));
        told.turns.stop();
        if gone {
            let steps = told.turns.gone();
            told.take(steps);
        } else {
            told.life("b", "cancelled");
        }
        assert_eq!(
            told.all,
            ["m1 says", "m2 unread", "m1 stopped by the person"]
        );
        assert!(!told.turns.stopping());
    }
}
