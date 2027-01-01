use std::sync::atomic::Ordering;

use super::*;
use crate::servers::StopState;

fn server(id: &str, port: u16, session: Option<&str>) -> Server {
    Server {
        id: id.to_string(),
        port,
        host: "127.0.0.1".to_string(),
        url: format!("http://localhost:{port}"),
        name: Some("vite".to_string()),
        folder: None,
        started_at_ms: None,
        session_id: session.map(str::to_string),
        from: None,
        job_id: None,
        group: None,
        can_stop: true,
        also_ends: Vec::new(),
        ask_first: session.is_none(),
        why_not: None,
    }
}

fn ids(shown: &Shown, all: bool) -> Vec<String> {
    let servers = shown.answer(all).servers;
    servers.into_iter().map(|server| server.id).collect()
}

#[test]
fn a_server_leaves_when_it_was_missing_twice() {
    let one = server("a", 5173, Some("chat"));
    let first = Shown::after(None, Some(vec![one.clone()]), 1);
    let missing = Shown::after(Some(&first), Some(vec![]), 2);
    assert_eq!(ids(&missing, false), ["a"], "it may be restarting");
    assert!(same(&first.answer(false), &missing.answer(false)));
    // Back in time: as if nothing had been.
    let back = Shown::after(Some(&missing), Some(vec![one]), 3);
    let missing = Shown::after(Some(&back), Some(vec![]), 4);
    assert_eq!(ids(&missing, false), ["a"]);
    let gone = Shown::after(Some(&missing), Some(vec![]), 5);
    assert!(ids(&gone, false).is_empty());
}

#[test]
fn one_that_took_its_place_is_not_shown_beside_it() {
    let old = server("a", 5173, Some("chat"));
    let first = Shown::after(None, Some(vec![old]), 1);
    let new = server("b", 5173, Some("chat"));
    let next = Shown::after(Some(&first), Some(vec![new]), 2);
    assert_eq!(ids(&next, false), ["b"]);
    // Two of one chat on one port, on two addresses: the one that stays did
    // not take the other's place.
    let both = vec![
        server("a", 5173, Some("chat")),
        server("b", 5173, Some("chat")),
    ];
    let first = Shown::after(None, Some(both), 1);
    let other = server("b", 5173, Some("chat"));
    let next = Shown::after(Some(&first), Some(vec![other]), 2);
    assert_eq!(ids(&next, false), ["a", "b"]);
}

/// One of two in a group restarts itself: neither row blinks.
#[test]
fn what_ends_together_is_said_until_the_other_is_gone() {
    let with = |id: &str, port: u16, other: &[u16]| Server {
        also_ends: other.to_vec(),
        ask_first: !other.is_empty(),
        ..server(id, port, Some("chat"))
    };
    let both = vec![with("a", 1, &[2]), with("b", 2, &[1])];
    let first = Shown::after(None, Some(both), 1);
    let missing = Shown::after(Some(&first), Some(vec![with("a", 1, &[])]), 2);
    assert!(same(&first.answer(false), &missing.answer(false)));
    let gone = Shown::after(Some(&missing), Some(vec![with("a", 1, &[])]), 3);
    assert_eq!(
        gone.answer(false).servers,
        [with("a", 1, &[]).without_chat()]
    );
}

/// The other one of two is missing, and a third has come that iii didn't start.
#[test]
fn what_ends_together_now_is_said_beside_what_is_missing() {
    let with = |id: &str, port: u16, session, other: u16, ask_first| Server {
        also_ends: vec![other],
        ask_first,
        ..server(id, port, session)
    };
    let chat = Some("chat");
    let both = vec![with("a", 2, chat, 3, false), with("b", 3, chat, 2, false)];
    let first = Shown::after(None, Some(both), 1);
    let now = vec![with("a", 2, chat, 1, true), with("c", 1, None, 2, true)];
    let missing = Shown::after(Some(&first), Some(now.clone()), 2);
    let of_a = |shown: &Shown| {
        let mut servers = shown.answer(true).servers.into_iter();
        let a = servers.find(|server| server.id == "a").unwrap();
        (a.also_ends, a.ask_first)
    };
    assert_eq!(of_a(&missing), (vec![1, 3], true));
    let gone = Shown::after(Some(&missing), Some(now), 3);
    assert_eq!(of_a(&gone), (vec![1], true));
}

#[test]
fn a_machine_that_cant_be_read_says_so() {
    let nothing = Shown::after(None, None, 1).answer(true);
    assert!(!nothing.supported && nothing.servers.is_empty());
    // One reading that failed changes nothing yet.
    let first = Shown::after(None, Some(vec![server("a", 1, None)]), 1);
    let failed = Shown::after(Some(&first), None, 2);
    assert!(same(&first.answer(true), &failed.answer(true)));
    let still = Shown::after(Some(&failed), None, 3).answer(true);
    assert!(!still.supported && still.servers.is_empty());
}

#[test]
fn an_observer_takes_the_answer_it_asked_for() {
    let call = |metadata: Value| Call {
        metadata: Some(metadata),
        ..Call::default()
    };
    let all = json!({ "all": true });
    for args in [json!({}), json!({ "all": false }), Value::Null] {
        assert!(wants("page", &args, &call(json!({ "all": false }))));
        assert!(!wants("page", &args, &call(json!({ "all": true }))));
    }
    assert!(wants("page", &all, &call(json!({ "all": true }))));
    assert!(!wants("page", &all, &call(json!({ "all": false }))));
    let first = call(json!({ "for_observer": "page" }));
    assert!(wants("page", &all, &first) && !wants("other", &all, &first));
    assert!(!wants("page", &all, &Call::default()));
}

fn readings(servers: &Servers) -> usize {
    servers.0.readings.load(Ordering::Relaxed)
}

fn sent(servers: &Servers) -> Vec<Value> {
    let sent = servers.sent().into_iter();
    sent.map(|(metadata, _)| metadata).collect()
}

#[tokio::test]
async fn nothing_is_read_while_nobody_observes() {
    let servers = Servers::new(None, None);
    for _ in 0..3 {
        assert!(!servers.look().await);
    }
    assert_eq!((readings(&servers), sent(&servers).len()), (0, 0));

    // One reading for every observer, and none more for the second.
    servers.observe_for_test(true);
    servers.send_current("first", false).await;
    servers.send_current("second", true).await;
    assert_eq!(readings(&servers), 1);
    assert_eq!(
        sent(&servers),
        [
            json!({ "for_observer": "first" }),
            json!({ "for_observer": "second" })
        ]
    );
    assert!(servers.look().await);
    assert_eq!(readings(&servers), 2);
    assert!(keeps_scanner(&servers).await);

    servers.observe_for_test(false);
    assert!(!servers.look().await);
    assert_eq!(readings(&servers), 2);
    assert!(!keeps_scanner(&servers).await);
}

async fn keeps_scanner(servers: &Servers) -> bool {
    servers.0.reader.lock().await.scanner.is_some()
}

#[tokio::test]
async fn lists_close_together_share_a_reading_and_a_stop_reads_anew() {
    let servers = Servers::new(None, None);
    let first = servers.list(ListRequest::default()).await;
    let second = servers.list(ListRequest { all: true }).await;
    assert_eq!(readings(&servers), 1);
    assert_eq!(first.read_at_ms, second.read_at_ms);
    assert!(!keeps_scanner(&servers).await, "nobody observes");

    let request = json!({ "id": "1-1-1" });
    let stopped = servers.stop(serde_json::from_value(request).unwrap()).await;
    assert_eq!(stopped.unwrap().state, StopState::Gone);
    assert_eq!(readings(&servers), 2);
}
