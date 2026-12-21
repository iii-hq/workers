//! The event without an engine: what counts as a change, what goes out as
//! one, and what never goes out.

use serde_json::json;

use super::*;

fn snapshot() -> Snapshot {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/accounts/tmux.accounts.list.json"
    ))
    .unwrap()
}

fn seen(claude: Snapshot) -> Seen {
    let mut seen = Seen::default();
    seen.read_claude(&claude);
    seen
}

fn changes(edit: impl FnOnce(&mut Snapshot)) -> Vec<(&'static str, ChangeKind, Subject)> {
    let mut after = snapshot();
    edit(&mut after);
    seen(snapshot()).changes(&seen(after))
}

fn kinds(changes: &[(&'static str, ChangeKind, Subject)]) -> Vec<ChangeKind> {
    changes.iter().map(|(_, kind, _)| *kind).collect()
}

// Prevents: a change told as another, or a new reading of the same numbers
// told at all (contract §2.7).
#[test]
fn each_change_of_tmuxs_feed_has_its_kind() {
    let renamed = changes(|s| s.accounts[1].name = "Home".into());
    assert_eq!(kinds(&renamed), [ChangeKind::Accounts]);
    assert_eq!(renamed[0].2, Subject::account("personal"));

    let switched = changes(|s| s.global = "personal".into());
    assert_eq!(kinds(&switched), [ChangeKind::Default]);
    assert_eq!(switched[0].2, Subject::account("personal"));
    let waiting = changes(|s| {
        s.pending_global = Some(json!({ "account": "personal", "at_ms": 1 }));
    });
    assert_eq!(kinds(&waiting), [ChangeKind::Default]);

    let checking = changes(|s| s.logins[0].state = "checking".into());
    assert_eq!(kinds(&checking), [ChangeKind::SignIn]);
    assert_eq!(
        checking[0].2,
        Subject {
            account: Some("client".into()),
            login_id: Some("login-client".into()),
            state: Some(SignInState::Checking),
        }
    );
    // Dropped from the list a while after it ended.
    assert!(changes(|s| s.logins.clear()).is_empty());

    let read = changes(|s| {
        let usage = s.accounts[0].usage.as_mut().unwrap();
        usage.week.as_mut().unwrap().used_percent = 63.0;
    });
    assert_eq!(kinds(&read), [ChangeKind::Usage]);
    let same = changes(|s| s.accounts[0].usage.as_mut().unwrap().as_of_ms += 60_000);
    assert!(same.is_empty());
    assert!(changes(|s| s.accounts[0].panes = 9).is_empty());

    let rules = changes(|s| s.rules = Some(json!({ "mode": "off" })));
    assert_eq!(kinds(&rules), [ChangeKind::Rules]);
    // A new account's usage is part of the news that it is there.
    let added = changes(|s| {
        let mut account = s.accounts[1].clone();
        account.id = "team".into();
        s.accounts.push(account);
    });
    assert_eq!(kinds(&added), [ChangeKind::Accounts]);
}

#[test]
fn codexs_usage_and_window_pins_are_told() {
    let before = seen(snapshot());
    let mut after = before.clone();
    after.codex = Some(json!({ "windows": [] }));
    let pin = WindowPin {
        pane: "%5".into(),
        name: "api".into(),
        folder: Some("/work/acme".into()),
        session: Some("acme".into()),
        account: "personal".into(),
    };
    after.windows.insert(pin.pane.clone(), pin);
    let changes = before.changes(&after);
    assert_eq!(
        changes,
        [
            (
                "claude-code",
                ChangeKind::Pins,
                Subject::account("personal")
            ),
            ("codex", ChangeKind::Usage, Subject::account("default")),
        ]
    );
    let mut renamed = after.clone();
    renamed.windows.get_mut("%5").unwrap().name = "web".into();
    let pinned = (
        "claude-code",
        ChangeKind::Pins,
        Subject::account("personal"),
    );
    assert_eq!(after.changes(&renamed), [pinned]);
}

// Prevents: a burst told as many events, or as one about the wrong thing.
#[test]
fn a_burst_is_one_event_named_by_what_asks_most() {
    let mut pending = Pending::default();
    add(&mut pending, ChangeKind::Usage, Subject::account("a"));
    add(&mut pending, ChangeKind::Usage, Subject::account("b"));
    assert_eq!(
        merged(&pending),
        Some((ChangeKind::Usage, Subject::default()))
    );
    let sign_in = |state| Subject {
        account: Some("a".into()),
        login_id: Some("l".into()),
        state: Some(state),
    };
    add(
        &mut pending,
        ChangeKind::SignIn,
        sign_in(SignInState::Waiting),
    );
    add(&mut pending, ChangeKind::SignIn, sign_in(SignInState::Done));
    assert_eq!(
        merged(&pending),
        Some((ChangeKind::SignIn, sign_in(SignInState::Done)))
    );
    add(&mut pending, ChangeKind::Default, Subject::account("a"));
    assert_eq!(
        merged(&pending),
        Some((ChangeKind::Default, Subject::account("a")))
    );
    assert_eq!(merged(&Pending::default()), None);
}

// Prevents: a list that says nothing changed when it did (nobody observing),
// or that disagrees with the event about the same change.
#[test]
fn the_revision_moves_with_what_the_list_reads() {
    let feed = Feed::default();
    let read = |used: u64, as_of_ms: u64| json!({ "used": used, "as_of_ms": as_of_ms });
    let first = feed.listed("claude-code", &read(1, 10));
    assert_eq!(feed.listed("claude-code", &read(1, 20)), first);
    let second = feed.listed("claude-code", &read(2, 20));
    assert_ne!(second, first);
    // The event told of the next change: the list that reads it agrees.
    let told = {
        let mut state = feed.state();
        let revision = state.revisions.get_mut("claude-code").unwrap();
        revision.value += 1;
        revision.announced = true;
        revision.value
    };
    assert_eq!(feed.listed("claude-code", &read(3, 20)), told);
    assert_eq!(feed.listed("claude-code", &read(3, 30)), told);
    assert_ne!(feed.listed("claude-code", &read(4, 30)), told);
}

// Prevents: a link or a code in what every observer gets (D106): the
// event's type has no field for one, and what the facade remembers of
// tmux's feed neither.
#[test]
fn the_event_has_no_place_for_a_link() {
    let schema = crate::surface::schema_value::<ChangedEvent>();
    let fields: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(
        fields,
        [
            "account", "change", "harness", "login_id", "revision", "state"
        ]
    );
    assert_eq!(schema["additionalProperties"], false);
    assert!(!format!("{:?}", seen(snapshot())).contains("secret-link"));
}
