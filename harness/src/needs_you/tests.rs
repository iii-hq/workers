//! The index's rules without an engine. What it reads from the ask store and
//! approval-gate is tested in `ask_store/tests.rs`, over its mock engine.
use super::*;

fn entry(extra: Value) -> Entry {
    let mut value = json!({"session_id": "s", "question_id": "q", "turn_id": "t",
        "questions": [{"header": "Permission", "question": "Run npm test? It is long.",
            "options": [{"label": "Allow once"}, {"label": "Deny"}]}],
        "about": {"class": "security"}, "asked_at": 100, "on_expiry": "block",
        "state": "open", "deliver_to": "claude-code"});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

fn permission(level: &str) -> Value {
    json!({"v": 2, "plain": "Run npm test in acme-web", "risk": {"level": level},
        "choices": [{"label": "Allow once", "kind": "allow_once"},
                    {"label": "Deny", "kind": "deny"}]})
}

fn tree(root: &str) -> Tree {
    Tree {
        root_session_id: root.into(),
        ..Tree::default()
    }
}

pub(super) fn item(id: &str, root: &str, since_ms: i64) -> Item {
    let mut item = finish(
        ask_draft(&entry(json!({"session_id": root, "question_id": id})), None).unwrap(),
        &tree(root),
    );
    item.id = id.into();
    item.since_ms = since_ms;
    item
}

// Prevents: a kind the apps cannot route, or a notification with actions on
// a card that needs reading (permission-requests §8.2, D2).
#[test]
fn each_card_is_the_kind_its_object_says() {
    let normal = ask_draft(&entry(json!({"permission": permission("normal")})), None).unwrap();
    assert_eq!(
        (normal.kind, normal.risk, normal.summary.as_str()),
        (
            ItemKind::Permission,
            Risk::Normal,
            "Run npm test in acme-web"
        )
    );
    let quick = normal.quick.unwrap();
    assert_eq!(quick.allow.payload["answers"][0]["choice"], "Allow once");
    assert_eq!(quick.deny.payload["answers"][0]["choice"], "Deny");

    let high = ask_draft(&entry(json!({"permission": permission("high")})), None).unwrap();
    assert_eq!((high.risk, high.quick), (Risk::High, None));
    // A choice whose label the question does not offer: no quick answer.
    let mut odd = permission("normal");
    odd["choices"][1]["label"] = json!("Never");
    assert!(
        ask_draft(&entry(json!({ "permission": odd })), None)
            .unwrap()
            .quick
            .is_none()
    );

    let trust = ask_draft(
        &entry(json!({"trust": {"v": 2, "path": "/home/u/code/acme-web",
        "display": "~/code/acme-web"}})),
        None,
    )
    .unwrap();
    assert_eq!(
        (trust.kind, trust.risk, trust.summary.as_str()),
        (ItemKind::Trust, Risk::High, "Trust ~/code/acme-web")
    );
    let terminal = ask_draft(&entry(json!({"terminal": {"v": 1}})), None).unwrap();
    assert_eq!(
        (terminal.kind, terminal.summary.as_str()),
        (ItemKind::Terminal, "Needs you in the terminal")
    );
    // A message another session sent: read before it is answered, so never
    // with actions on the notification (held-messages §5.7).
    let held = ask_draft(
        &entry(
            json!({"held_message": {"v": 1, "sender": {"name": "Release checklist"},
        "body": "The staging build is ready."}}),
        ),
        None,
    )
    .unwrap();
    assert_eq!(
        (held.kind, held.risk, held.summary.as_str()),
        (
            ItemKind::Message,
            Risk::High,
            "Message from Release checklist"
        )
    );
    assert_eq!(held.quick, None);
    assert_eq!(json!(held.kind), "message");
    let nameless = ask_draft(&entry(json!({"held_message": {"v": 1}})), None).unwrap();
    assert_eq!(nameless.summary, "Message from another conversation");
    let question = ask_draft(&entry(json!({ "deliver_to": null })), None).unwrap();
    assert_eq!(
        (question.kind, question.summary.as_str(), question.quick),
        (ItemKind::Question, "Run npm test?", None)
    );
}

// Prevents: a settled card still counted, or an answer in flight dropped
// from the count before the agent took it.
#[test]
fn a_card_waits_while_open_or_answering_and_after_a_failed_relay() {
    assert!(
        ask_draft(
            &entry(json!({"state": "answering", "outcome": "answered"})),
            None
        )
        .is_some()
    );
    assert!(ask_draft(&entry(json!({"state": "expired"})), None).is_some());
    for state in ["answered", "dismissed", "withdrawn"] {
        assert!(
            ask_draft(&entry(json!({ "state": state })), None).is_none(),
            "{state}"
        );
    }
    let failed = ask_draft(
        &entry(json!({"state": "answered", "outcome": "answered",
        "relay": {"state": "failed", "at_ms": 900}})),
        None,
    )
    .unwrap();
    assert_eq!(
        (failed.kind, failed.since_ms, failed.summary.as_str()),
        (
            ItemKind::RelayFailed,
            900,
            "The agent didn't take your answer"
        )
    );
    let named = ask_draft(
        &entry(json!({"state": "answered", "relay": {"state": "failed", "at_ms": 900}})),
        Some("Claude Code"),
    )
    .unwrap();
    assert_eq!(named.summary, "Claude Code didn't take your answer");
    assert_eq!(failed.id, ask_item_id("s", "q"));
    let applied = entry(json!({"state": "answered", "relay": {"state": "applied", "at_ms": 1}}));
    assert!(ask_draft(&applied, None).is_none());
}

// Prevents: one-tap answers on a held call the gate never marked safe, and
// an item for a call already allowed and resuming.
#[test]
fn a_held_call_is_high_risk_unless_the_gate_marks_it_ordinary() {
    let record = json!({"session_id": "s", "function_call_id": "fc", "function_id": "shell::exec",
        "pending_at": 5, "kind": "function", "session_title": "Fix the build"});
    let draft = approval_draft(&record).unwrap();
    assert_eq!(
        (
            draft.id.as_str(),
            draft.risk,
            draft.summary.as_str(),
            draft.since_ms
        ),
        ("ny_a_1_s.fc", Risk::High, "Call shell::exec", 5)
    );
    assert!(draft.quick.is_none());
    // Its title is the session's when the session is the root.
    assert_eq!(
        finish(draft, &tree("s")).title.as_deref(),
        Some("Fix the build")
    );

    let mut ordinary = record.clone();
    ordinary["ordinary"] = json!(true);
    let quick = approval_draft(&ordinary).unwrap().quick.unwrap();
    assert_eq!(quick.allow.function_id, approvals::RESOLVE_FN);
    assert_eq!(
        quick.deny.payload,
        json!({"session_id": "s", "function_call_id": "fc", "decision": "deny"})
    );
    // The namespace the call is held in rides along: the gate allows a call
    // held in another namespace only with it.
    ordinary["namespace"] = json!("project");
    let quick = approval_draft(&ordinary).unwrap().quick.unwrap();
    assert_eq!(
        quick.allow.payload,
        json!({"session_id": "s", "function_call_id": "fc", "decision": "allow",
            "namespace": "project"})
    );
    assert_eq!(quick.deny.payload["namespace"], "project");

    let access = json!({"session_id": "s", "function_call_id": "fa", "kind": "filesystem_access",
        "access_request": {"requested_root": "/srv/data"}});
    assert_eq!(
        approval_draft(&access).unwrap().summary,
        "Allow access to /srv/data"
    );
    let mut approved = record;
    approved["approved"] = json!(true);
    assert!(approval_draft(&approved).is_none());
    assert!(approval_draft(&json!({"session_id": "s"})).is_none());
}

// Prevents: an item whose harness, title or sub-agent the apps must look up
// themselves.
#[test]
fn an_item_takes_its_tree() {
    let child = Tree {
        root_session_id: "root".into(),
        side_chat_of: None,
        parent_session_id: Some("root".into()),
        title: Some("Pricing page review".into()),
        name: Some("Update billing tests".into()),
        harness: None,
        known: true,
        failed: false,
    };
    let item = finish(
        ask_draft(&entry(json!({"session_id": "child"})), None).unwrap(),
        &child,
    );
    assert_eq!(
        item.harness, "claude-code",
        "the worker namespace, when the session's harness is unknown"
    );
    assert_eq!(item.title.as_deref(), Some("Pricing page review"));
    assert_eq!(
        item.subagent,
        Some(Subagent {
            session_id: "child".into(),
            name: "Update billing tests".into(),
        })
    );
    let own = finish(
        ask_draft(&entry(json!({ "deliver_to": null })), None).unwrap(),
        &tree("s"),
    );
    assert_eq!((own.harness.as_str(), own.subagent), ("iii", None));
    // The card's own sub-agent wins over the tree's.
    let mut asked = permission("normal");
    asked["subagent"] = json!({"session_id": "x", "name": "Reviewer"});
    let item = finish(
        ask_draft(
            &entry(json!({"session_id": "child", "permission": asked})),
            None,
        )
        .unwrap(),
        &child,
    );
    assert_eq!(item.subagent.unwrap().name, "Reviewer");
}

// Prevents: consumers missing a change (two changes with one revision) or
// notifying for nothing (an event when nothing changed).
#[test]
fn every_change_bumps_the_revision_once() {
    let index = NeedsYou::starting_at(40);
    let first = index.apply("a", Some(item("a", "r", 1)));
    assert_eq!(
        first,
        [NeedsYouEvent {
            item_id: "a".into(),
            root_session_id: "r".into(),
            op: NeedsYouOp::Set,
            revision: 41,
        }]
    );
    assert_eq!(index.apply("a", Some(item("a", "r", 1))), []);
    let mut changed = item("a", "r", 1);
    changed.summary = "Edit src/billing.ts".into();
    assert_eq!(index.apply("a", Some(changed))[0].revision, 42);
    assert_eq!(index.get("a").unwrap().revision, 42);
    let cleared = index.apply("a", None);
    assert_eq!(
        (cleared.len(), cleared[0].op, cleared[0].revision),
        (1, NeedsYouOp::Clear, 43)
    );
    assert_eq!(index.apply("a", None), []);
    assert_eq!(index.revision(), 43);
}

// Prevents: a consumer that follows one conversation never told that an
// item left it (a fallback tree corrected to the real root): a move clears
// the root it left and sets the new one, at the change's one revision.
#[test]
fn an_item_that_moves_tells_both_roots() {
    let index = NeedsYou::starting_at(40);
    index.apply("a", Some(item("a", "child", 1)));
    let moved = index.apply("a", Some(item("a", "root", 1)));
    let seen: Vec<(&str, NeedsYouOp, u64)> = moved
        .iter()
        .map(|e| (e.root_session_id.as_str(), e.op, e.revision))
        .collect();
    assert_eq!(
        seen,
        [
            ("child", NeedsYouOp::Clear, 42),
            ("root", NeedsYouOp::Set, 42)
        ]
    );
    let mut changed = item("a", "root", 1);
    changed.summary = "Edit src/billing.ts".into();
    assert_eq!(index.apply("a", Some(changed)).len(), 1, "within one root");
}

// Prevents: a question that ends the snooze it was put off with, and an
// approval that stays hidden behind one the person made without seeing it.
#[test]
fn only_what_can_be_put_off_respects_a_later_snooze() {
    let index = NeedsYou::starting_at(0);
    for (kind, since) in [
        (ItemKind::Question, Some(7)),
        (ItemKind::RelayFailed, Some(7)),
        (ItemKind::Permission, None),
        (ItemKind::Approval, None),
    ] {
        let mut waits = item("a", "main", 7);
        waits.kind = kind;
        index.apply("a", Some(waits));
        assert_eq!(index.wakes("a"), Some(("main".into(), since)), "{kind:?}");
    }
    index.apply("a", None);
    assert_eq!(index.wakes("a"), None);
}

// Prevents: a restarted harness reusing revisions an app already saw, so the
// app takes the new index for a stale one.
#[test]
fn the_revision_starts_from_the_clock() {
    let before = AgentMessage::now_ms() as u64;
    assert!(NeedsYou::default().revision() >= before);
}

// Prevents: a client that offers snooze with a harness that wakes nobody.
#[test]
fn the_list_says_that_what_waits_ends_a_snooze() {
    let answer = NeedsYou::starting_at(7).list(&ListRequest::default());
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        json!({ "items": [], "revision": 7, "wakes_snoozed": true })
    );
}

// Prevents: a conversation's row counting another conversation's items.
#[test]
fn list_filters_by_tree_or_session_and_orders_by_since() {
    let index = NeedsYou::starting_at(0);
    index.apply("late", Some(item("late", "r1", 30)));
    index.apply("early", Some(item("early", "r1", 10)));
    index.apply("other", Some(item("other", "r2", 20)));
    let ids = |req: ListRequest| -> Vec<String> {
        index.list(&req).items.into_iter().map(|i| i.id).collect()
    };
    assert_eq!(ids(ListRequest::default()), ["early", "other", "late"]);
    assert_eq!(
        ids(ListRequest {
            root_session_id: Some("r1".into()),
            session_id: None,
        }),
        ["early", "late"]
    );
    assert_eq!(
        ids(ListRequest {
            root_session_id: None,
            session_id: Some("r2".into()),
        }),
        ["other"]
    );
    assert_eq!(index.list(&ListRequest::default()).revision, 3);
}

fn held(call: &str) -> Item {
    let mut item = item(&approval_item_id("s", call), "s", 1);
    item.kind = ItemKind::Approval;
    item
}

fn ids(index: &NeedsYou) -> Vec<String> {
    index
        .list(&ListRequest::default())
        .items
        .into_iter()
        .map(|i| i.id)
        .collect()
}

// Prevents: a reconcile that started before a live event undoing it, and a
// late created event bringing a resolved call back.
#[test]
fn a_reconcile_leaves_what_live_events_changed_since_it_started() {
    let index = NeedsYou::starting_at(0);
    index.approval_created(held("old"), 0);
    let started = index.generation();
    // While the gate's list is read: one call resolves, one is held.
    index.approval_resolved(&approval_item_id("s", "old"), 1_000, 1_000);
    index.approval_created(held("new"), 1_000);
    // The list read before both still names "old" and not "new".
    let listed = BTreeMap::from([(approval_item_id("s", "old"), held("old"))]);
    assert!(
        index
            .reconcile_approvals(started, listed, true, 1_000)
            .is_empty()
    );
    assert_eq!(ids(&index), [approval_item_id("s", "new")]);
    // A later reconcile is the truth again, but a call resolved a moment ago
    // stays gone.
    let started = index.generation();
    let listed = BTreeMap::from([(approval_item_id("s", "old"), held("old"))]);
    let events = index.reconcile_approvals(started, listed, true, 2_000);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].op, NeedsYouOp::Clear);
    assert!(ids(&index).is_empty());
    // Asks are not the gate's to clear.
    index.apply("ny_q_1_s.q", Some(item("ny_q_1_s.q", "s", 1)));
    assert!(
        index
            .reconcile_approvals(index.generation(), BTreeMap::new(), true, 2_000)
            .is_empty()
    );
    assert_eq!(ids(&index), ["ny_q_1_s.q"]);
}

// Prevents: a call that waits for a yes nobody sees, because the model gave it the id of
// one that was resolved a moment ago.
#[test]
fn a_new_call_with_the_id_of_a_resolved_one_is_shown() {
    let id = approval_item_id("s", "call_0");
    let again = || Item {
        since_ms: 1_001,
        ..held("call_0")
    };
    let index = NeedsYou::starting_at(0);
    index.approval_resolved(&id, 1_000, 1_000);
    assert_eq!(index.approval_created(again(), 1_002).len(), 1);

    // The first one's event comes after the second one's.
    let index = NeedsYou::starting_at(0);
    assert_eq!(index.approval_created(again(), 1_002).len(), 1);
    assert_eq!(index.approval_resolved(&id, 1_000, 1_000), []);
    assert_eq!(ids(&index), std::slice::from_ref(&id));

    // Its event was lost, and the gate lists it.
    let index = NeedsYou::starting_at(0);
    index.approval_resolved(&id, 1_000, 1_000);
    let listed = BTreeMap::from([(id.clone(), again())]);
    let events = index.reconcile_approvals(index.generation(), listed, true, 1_002);
    assert_eq!(events.len(), 1);
    assert_eq!(ids(&index), [id]);
}

// Prevents: a card left over or missing when the four events of two calls with one id
// arrive mixed up: after every event, what is known of the newer call decides.
#[test]
fn two_calls_with_one_id_in_any_order_of_their_events() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Event {
        Created(i64),
        Resolved(i64),
    }
    use Event::{Created, Resolved};
    let id = approval_item_id("s", "call_0");
    let all = [Created(10), Resolved(20), Created(30), Resolved(40)];
    let mut orders = 0;
    for code in 0..256_usize {
        let order = [0, 2, 4, 6].map(|shift| all[(code >> shift) & 3]);
        if all.iter().any(|event| !order.contains(event)) {
            continue;
        }
        orders += 1;
        let index = NeedsYou::starting_at(0);
        for (at, event) in order.iter().enumerate() {
            match *event {
                Created(since_ms) => {
                    let item = Item {
                        since_ms,
                        ..held("call_0")
                    };
                    index.approval_created(item, 100);
                }
                Resolved(resolved_at) => {
                    index.approval_resolved(&id, resolved_at, 100);
                }
            }
            let seen = &order[..=at];
            let resolved = seen.iter().filter_map(|event| match event {
                Resolved(at) => Some(*at),
                Created(_) => None,
            });
            let resolved = resolved.max().unwrap_or(0);
            let held = seen.iter().filter_map(|event| match event {
                Created(at) if *at > resolved => Some(*at),
                _ => None,
            });
            let shown = index.index().items.get(&id).map(|item| item.since_ms);
            assert_eq!(shown, held.max(), "{seen:?}");
        }
    }
    assert_eq!(orders, 24);
}

// Prevents: a resolved call back in the list because the gate's clock is behind: how long
// it is remembered is the harness's own time.
#[test]
fn a_resolved_call_is_remembered_whatever_the_gates_clock_says() {
    let index = NeedsYou::starting_at(0);
    let now = 5 * RESOLVED_MEMORY_MS;
    index.approval_resolved(&approval_item_id("s", "fc"), 20, now);
    assert_eq!(index.approval_created(held("fc"), now + 1), []);
    assert!(ids(&index).is_empty());
}

// Prevents: a call the gate still holds hidden for good because its
// resolved event once came first: the memory of a resolved call lasts
// RESOLVED_MEMORY_MS, in every lookup, not only until the next resolve.
#[test]
fn a_resolved_call_is_remembered_for_a_while_only() {
    let index = NeedsYou::starting_at(0);
    let id = approval_item_id("s", "fc");
    index.approval_resolved(&id, 1_000, 1_000);
    let later = 1_000 + RESOLVED_MEMORY_MS;
    assert_eq!(index.approval_created(held("fc"), later - 1), []);
    assert_eq!(index.approval_created(held("fc"), later).len(), 1);

    let index = NeedsYou::starting_at(0);
    index.approval_resolved(&id, 1_000, 1_000);
    let listed = || BTreeMap::from([(id.clone(), held("fc"))]);
    let started = index.generation();
    assert!(
        index
            .reconcile_approvals(started, listed(), true, later - 1)
            .is_empty()
    );
    let events = index.reconcile_approvals(started, listed(), true, later);
    assert_eq!(
        (events.len(), ids(&index)),
        (1, vec![id.clone()]),
        "the gate still holds it"
    );
}

// Prevents: a card back in the list because the created event of a call came after a list
// that no longer had it; and one hidden that the gate, away for a moment, lists again.
#[test]
fn a_call_the_gate_no_longer_lists_comes_back_only_with_a_list() {
    let index = NeedsYou::starting_at(0);
    let id = approval_item_id("s", "call_0");
    let second = || Item {
        since_ms: 30,
        ..held("call_0")
    };
    let list = |items: Vec<Item>| {
        let items = items.into_iter().map(|item| (item.id.clone(), item));
        index.reconcile_approvals(index.generation(), items.collect(), true, 100)
    };
    index.approval_resolved(&id, 20, 100);
    assert_eq!(list(vec![second()]).len(), 1);
    assert_eq!(list(vec![]).len(), 1);

    assert_eq!(index.approval_created(second(), 100), []);
    assert!(ids(&index).is_empty());

    assert_eq!(list(vec![second()]).len(), 1);
    assert_eq!(ids(&index), std::slice::from_ref(&id));
    list(vec![]);
    let third = Item {
        since_ms: 31,
        ..held("call_0")
    };
    assert_eq!(index.approval_created(third, 100).len(), 1);
}

// Prevents: a gate list cut at its page cap clearing every held call
// beyond the pages read.
#[test]
fn a_truncated_list_clears_nothing() {
    let index = NeedsYou::starting_at(0);
    index.approval_created(held("unread"), 0);
    let started = index.generation();
    let listed = BTreeMap::from([(approval_item_id("s", "read"), held("read"))]);
    let events = index.reconcile_approvals(started, listed, false, 0);
    assert_eq!(events.len(), 1);
    assert_eq!(
        ids(&index),
        [
            approval_item_id("s", "read"),
            approval_item_id("s", "unread")
        ]
    );
}

// Prevents: a stale approval item that no worker change ever corrects (the
// gate's resolved event lost while nothing restarts): the reconcile also
// runs every RECONCILE_EVERY, and at once on a worker change.
#[tokio::test(start_paused = true)]
async fn the_gate_is_reconciled_every_minute_or_on_a_worker_change() {
    let kick = tokio::sync::Notify::new();
    let start = tokio::time::Instant::now();
    approvals::next_round(&kick).await;
    assert_eq!(start.elapsed(), approvals::RECONCILE_EVERY);

    let start = tokio::time::Instant::now();
    kick.notify_one();
    approvals::next_round(&kick).await;
    assert_eq!(start.elapsed(), std::time::Duration::ZERO);
}

// Prevents: a one-tap Allow on a request the provider marked normal while
// one of its marks says it reaches outside the project, the network or
// other people's words (D19); and a level the harness does not know read
// as normal.
#[test]
fn a_high_risk_mark_makes_the_request_high_risk() {
    for mark in HIGH_RISK_MARKS {
        let mut marked = permission("normal");
        marked["risk"]["marks"] = json!([{"mark": "inside_project", "tone": "info"},
            {"mark": mark, "tone": "caution", "text": "…"}]);
        let draft = ask_draft(&entry(json!({ "permission": marked })), None).unwrap();
        assert_eq!((draft.risk, draft.quick), (Risk::High, None), "{mark}");
    }
    let mut info = permission("normal");
    info["risk"]["marks"] = json!([{"mark": "inside_project", "tone": "info"}]);
    let draft = ask_draft(&entry(json!({ "permission": info })), None).unwrap();
    assert_eq!(draft.risk, Risk::Normal);
    assert!(draft.quick.is_some());
    for level in [json!("medium"), Value::Null] {
        let mut odd = permission("normal");
        odd["risk"]["level"] = level.clone();
        let draft = ask_draft(&entry(json!({ "permission": odd })), None).unwrap();
        assert_eq!((draft.risk, draft.quick), (Risk::High, None), "{level}");
    }
}

// Prevents: a notification's Allow answering only the first of a card's
// questions.
#[test]
fn quick_answers_are_for_one_question_cards_only() {
    let two = entry(json!({"permission": permission("normal"), "questions": [
        {"header": "Permission", "question": "Run npm test?",
            "options": [{"label": "Allow once"}, {"label": "Deny"}]},
        {"header": "Scope", "question": "Remember it?",
            "options": [{"label": "Allow once"}, {"label": "Deny"}]}]}));
    let draft = ask_draft(&two, None).unwrap();
    assert_eq!((draft.risk, draft.quick), (Risk::Normal, None));
}

// Prevents: a notification action that cannot work: a scalar `choice` for
// a multi-select question (the answer is refused), or a quick answer on a
// card whose answer is already reserved (the card takes no second one).
#[test]
fn quick_answers_are_for_open_single_select_cards_only() {
    let multi = entry(json!({"permission": permission("normal"), "questions": [
        {"header": "Permission", "question": "Run npm test?", "multi_select": true,
            "options": [{"label": "Allow once"}, {"label": "Deny"}]}]}));
    assert_eq!(ask_draft(&multi, None).unwrap().quick, None);
    let reserved = entry(json!({"permission": permission("normal"),
        "state": "answering", "outcome": "answered"}));
    let draft = ask_draft(&reserved, None).unwrap();
    assert_eq!((draft.kind, draft.quick), (ItemKind::Permission, None));
}

// Prevents: two items with one id (a session id with a dot, or an ask and a
// held call), so one hides or clears the other.
#[test]
fn item_ids_never_collide() {
    let ids = [
        ask_item_id("a.b", "c"),
        ask_item_id("a", "b.c"),
        approval_item_id("a.b", "c"),
        approval_item_id("a", "b.c"),
        ask_item_id("appr_s", "q"),
        approval_item_id("s", "q"),
        ask_item_id("1_s", "q"),
        ask_item_id("s", "q"),
    ];
    let unique: std::collections::BTreeSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    assert_eq!(ask_item_id("s", "q"), "ny_q_1_s.q");
    assert_eq!(approval_item_id("sess", "fc"), "ny_a_4_sess.fc");
}

// Prevents: a revision a restarted harness hands out again because the
// kept high-water mark fell behind the counter.
#[test]
fn the_kept_revision_mark_stays_ahead_of_the_counter() {
    let index = NeedsYou::starting_at(10);
    index.seed(5_000);
    assert_eq!(index.revision(), 5_001);
    assert!(index.reserved() > index.revision());
    for n in 0..3_000 {
        let mut changed = item("a", "r", 1);
        changed.summary = format!("change {n}");
        index.apply("a", Some(changed));
        assert!(index.reserved() > index.revision(), "at {n}");
    }
    // A mark behind the clock does not pull the counter back.
    let index = NeedsYou::starting_at(9_000);
    index.seed(10);
    assert_eq!(index.revision(), 9_000);
}
