use super::*;

fn agent(name: &str, model: Option<(&str, Option<&str>)>, account: Option<&str>) -> Agent {
    Agent {
        name: name.into(),
        model: model.map(|(id, name)| RanModel {
            id: id.into(),
            name: name.map(str::to_string),
        }),
        account: account.map(str::to_string),
        profile: None,
    }
}

fn codex_to_two(state: State) -> Details {
    let old = agent(
        "Codex",
        Some(("gpt-6-astra", Some("GPT-6 Astra"))),
        Some("Work"),
    );
    Details {
        state,
        ..planned("acp-codex", "acp-two", old, "Two")
    }
}

// Prevents: a client that knows nothing of a handover showing an empty line,
// or a line that says "done" of a move that is not.
#[test]
fn every_state_reads_as_a_plain_sentence() {
    let mut details = codex_to_two(State::HandingOver);
    assert_eq!(
        sentence(&details, Next::Again),
        "Handing over from Codex (GPT-6 Astra, account Work) to Two."
    );
    details.state = State::Done;
    details.new_agent = agent("Two", Some(("two-large", None)), None);
    let gave = |messages, calls, left_out| Earlier {
        messages,
        calls,
        left_out,
        before_entry_id: "e_1".into(),
    };
    for (earlier, said) in [
        (
            gave(42, 76, 6),
            "Two got 42 earlier messages and 76 calls; 6 items were left out for size.",
        ),
        (gave(1, 1, 0), "Two got 1 earlier message and 1 call."),
        (
            gave(2, 0, 1),
            "Two got 2 earlier messages; 1 item was left out for size.",
        ),
        (gave(0, 0, 0), "There was nothing earlier to hand over."),
    ] {
        details.earlier = Some(earlier);
        assert_eq!(
            sentence(&details, Next::Never),
            format!(
                "Handed over from Codex (GPT-6 Astra, account Work) to Two (two-large). {said}"
            )
        );
    }
    details.earlier = None;
    assert!(sentence(&details, Next::Never).ends_with("to Two (two-large)."));
}

#[test]
fn a_changed_permission_mode_is_told_in_every_state() {
    for state in [State::HandingOver, State::Done, State::Failed] {
        let mut details = codex_to_two(state);
        let changed = "This chat goes to Manual, because Codex asked for more than Full.";
        details.permissions = Some(changed.into());
        let said = sentence(&details, Next::Again);
        assert!(
            said.ends_with(&format!(". {changed}")) || state == State::Failed,
            "{said}"
        );
        assert!(said.ends_with(changed), "{said}");
    }
}

// Prevents: a failed move that does not say who has the chat.
#[test]
fn a_failure_says_why_and_who_has_the_chat() {
    let mut details = codex_to_two(State::Failed);
    details.old_agent = agent("Codex", None, None);
    details.reason = Some("Two is signed out.".into());
    let failed = "Handing over from Codex to Two failed: Two is signed out.";
    assert_eq!(
        sentence(&details, Next::Again),
        format!(
            "{failed} The chat is with Two now, which gets the earlier messages with the next message."
        )
    );
    assert_eq!(
        sentence(&details, Next::Never),
        format!("{failed} The chat is with Two now, without the earlier messages.")
    );
    assert_eq!(
        sentence(&details, Next::Unknown),
        format!("{failed} The chat is with Two now.")
    );
    details.now = Some("acp-codex".into());
    assert_eq!(
        sentence(&details, Next::Never),
        format!("{failed} The chat is still with Codex.")
    );
    details.now = Some("acp-three".into());
    assert_eq!(sentence(&details, Next::Never), failed);
    details.now = None;
    assert_eq!(
        sentence(&details, Next::Never),
        format!(
            "{failed} It is not known whether the chat is with Codex or Two: its next message shows it."
        )
    );
}

// Prevents: a person asked again for what they had always allowed, with nothing
// that says why.
#[test]
fn ended_approvals_are_said_in_every_state() {
    for state in [State::HandingOver, State::Done, State::Failed] {
        let mut details = codex_to_two(state);
        details.reason = Some("Two is signed out.".into());
        let plain = sentence(&details, Next::Again);
        details.approvals_ended = true;
        assert_eq!(
            sentence(&details, Next::Again),
            format!("{plain} What you had always allowed Codex in this chat has ended.")
        );
    }
}

// Prevents: a person who expects the new agent to follow what only iii's does.
#[test]
fn what_stays_behind_is_named_until_the_end() {
    let mut old = agent("iii", None, None);
    old.profile = Some("Reviewer".into());
    let mut details = planned("iii", "acp-two", old, "Two");
    let kinds = |kinds: &[&str]| kinds.iter().map(|kind| kind.to_string()).collect();
    details.left_behind = kinds(&["profile", "instructions", "hooks", "some_new_kind"]);
    let staying = "Not taken along from iii: the profile Reviewer, the instructions and the hooks.";
    assert_eq!(
        sentence(&details, Next::Again),
        format!("Handing over from iii to Two. {staying}")
    );
    details.state = State::Done;
    assert_eq!(
        sentence(&details, Next::Never),
        format!("Handed over from iii to Two. {staying}")
    );
    details.left_behind = kinds(&["hooks"]);
    assert!(sentence(&details, Next::Never).ends_with(" Not taken along from iii: the hooks."));
    details.state = State::Failed;
    details.reason = Some("Two is signed out.".into());
    assert!(!sentence(&details, Next::Never).contains("Not taken along"));
}

#[test]
fn a_reason_is_one_short_line() {
    assert_eq!(
        one_line("exited:\n  no  such file"),
        "exited: no such file."
    );
    assert_eq!(one_line("Why?"), "Why?");
    let long = one_line(&"é".repeat(REASON_CHARS + 1));
    assert_eq!(long, "é".repeat(REASON_CHARS) + "…");
}

// Prevents: "done" for an agent that never read the chat, and a chat whose
// worker is older saying "handing over" for ever.
#[test]
fn only_a_read_chat_is_done() {
    use EarlierPart::{Owed, Refused, Taken};
    use TurnStatus::{Cancelled, Completed, Failed};
    let done = Some((State::Done, Next::Never));
    let failed = |next| Some((State::Failed, next));
    let row = |asked, next, command| Row {
        owes_mode: Vec::new(),
        entry_id: "e_switch_1".into(),
        details: codex_to_two(State::HandingOver),
        older: None,
        written: true,
        shown: true,
        next,
        asked,
        command,
    };
    let (asked, not) = (
        row(true, Next::Again, false),
        row(false, Next::Again, false),
    );
    // Given it in a turn that failed: it may have been read.
    let maybe = row(false, Next::Unknown, false);
    let maybe_command = row(false, Next::Unknown, true);
    for (told, ended, row, expected) in [
        (Some(Taken), None, &asked, done),
        (Some(Taken), Some(Failed), &asked, done),
        (Some(Refused), Some(Failed), &asked, failed(Next::Never)),
        (Some(Owed), Some(Completed), &asked, None),
        (Some(Owed), Some(Cancelled), &not, None),
        (Some(Owed), Some(Failed), &asked, failed(Next::Again)),
        // A worker that says nothing of it, or a turn that never reached one.
        (None, Some(Completed), &asked, done),
        (None, Some(Completed), &not, None),
        (
            None,
            Some(Cancelled),
            &asked,
            Some((State::HandingOver, Next::Unknown)),
        ),
        (None, Some(Cancelled), &not, None),
        (None, Some(Cancelled), &maybe, None),
        (None, Some(Failed), &asked, failed(Next::Unknown)),
        (None, Some(Failed), &not, failed(Next::Again)),
        (None, Some(Completed), &maybe, done),
        (None, Some(Completed), &maybe_command, None),
        (None, Some(Failed), &maybe, failed(Next::Unknown)),
        (Some(Owed), Some(Completed), &maybe, None),
    ] {
        assert_eq!(
            verdict(told, ended, row),
            expected,
            "{told:?} {ended:?} {row:?}"
        );
    }
}

// Prevents: a move that was stored and never made taken for the one that brought
// the chat to where it is.
#[test]
fn a_move_that_was_never_made_leaves_the_one_before_it() {
    let row = |entry_id: &str, details, older| Row {
        owes_mode: Vec::new(),
        entry_id: entry_id.into(),
        details,
        older,
        written: true,
        shown: true,
        next: Next::Again,
        asked: false,
        command: false,
    };
    let two = row("e_two", codex_to_two(State::HandingOver), None);
    let left = agent("Two", None, None);
    let three = planned("acp-two", "acp-three", left, "Three");
    let three = row("e_three", three, Some(Box::new(two)));
    for (harness, entry) in [
        ("acp-three", Some("e_three")),
        ("acp-two", Some("e_two")),
        ("acp-codex", None),
    ] {
        let led = three.clone().that_led_to(harness);
        assert_eq!(led.map(|row| row.entry_id).as_deref(), entry, "{harness}");
    }
}
