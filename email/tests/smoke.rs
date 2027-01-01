//! Tiny in-process smoke tests. Real IMAP/SMTP integration tests land in PR 1.5
//! with greenmail + mock-smtp containers; these checks just verify config
//! parsing, manifest shape, and the `email::on-new-mail` event shape so
//! refactors don't silently drift.

use email::config::WorkerConfig;
use email::events::new_mail::{NewMailEvent, ON_NEW_MAIL_FN};
use email::manifest::build_manifest;
use email::watch::event::ON_EVENT_FN;

#[test]
fn manifest_lists_every_function_with_private_events() {
    let m = build_manifest();
    let fns = m["functions"].as_array().expect("functions array");
    assert_eq!(fns.len(), 13, "expected 13 functions in manifest");
    let ids: Vec<_> = fns.iter().map(|f| f["id"].as_str().unwrap_or("")).collect();
    for expected in [
        "email::send",
        "email::accounts::list",
        "email::list",
        "email::get",
        "email::search",
        "email::flag",
        "email::move",
        "email::attachment::get",
        "email::on-new-mail",
        "email::message::watch",
        "email::message::unwatch",
        "email::message::watch-status",
        "email::message::on-event",
    ] {
        assert!(ids.contains(&expected), "missing {expected}");
    }
    for event in [ON_NEW_MAIL_FN, ON_EVENT_FN] {
        let entry = fns.iter().find(|f| f["id"] == event).expect("an entry");
        assert_eq!(entry["private"], true, "{event}");
    }
}

#[test]
fn config_defaults_apply() {
    let cfg = WorkerConfig::default();
    assert_eq!(cfg.limits.max_attachment_bytes, 26_214_400);
    assert_eq!(cfg.limits.max_recipients, 100);
    assert_eq!(cfg.limits.send_timeout_ms, 30_000);
    assert_eq!(cfg.limits.imap_connect_timeout_ms, 15_000);
    assert_eq!(cfg.limits.max_catch_up_messages, 0);
    assert_eq!(cfg.limits.poll_interval_ms, 60_000);
    assert_eq!(cfg.limits.max_watch_days, 30);
    assert_eq!(cfg.limits.watch_grace_minutes, 60);
}

#[test]
fn new_mail_event_round_trips_the_wire_shape() {
    let wire = serde_json::json!({
        "event_id": "support/INBOX/7/12345",
        "account": "support",
        "folder": "INBOX",
        "uid": 12345,
        "uid_validity": 7,
        "message_id": "<abc@mx.example.com>",
        "from": "sender@example.com",
        "subject": "Ticket #42",
        "snippet": "first ~200 chars of body",
        "ts": "2026-05-28T10:14:00+00:00",
    });
    let event: NewMailEvent = serde_json::from_value(wire.clone()).expect("event parses");
    assert_eq!(event.account, "support");
    assert_eq!(event.uid, 12345);
    assert_eq!(event.uid_validity, Some(7));
    assert_eq!(event.event_id, "support/INBOX/7/12345");
    assert_eq!(serde_json::to_value(&event).unwrap(), wire);
}
