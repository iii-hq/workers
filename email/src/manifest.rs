use serde_json::{Value, json};

pub fn build_manifest() -> Value {
    json!({
        "name": "email",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Email worker — SMTP send + real-time IMAP read with IDLE push.",
        "functions": [
            { "id": "email::send",              "stability": "beta" },
            { "id": "email::accounts::list",    "stability": "stable" },
            { "id": "email::list",              "stability": "beta" },
            { "id": "email::get",               "stability": "beta" },
            { "id": "email::search",            "stability": "beta", "streams": "ndjson" },
            { "id": "email::flag",              "stability": "beta" },
            { "id": "email::move",              "stability": "beta" },
            { "id": "email::attachment::get",   "stability": "beta", "streams": "bytes" },
            {
                "id": "email::on-new-mail",
                "stability": "beta",
                "private": true,
                "description": "Called for each new message in a configured (account, folder), oldest first. With limits.max_catch_up_messages above 0 (default 0) also for mail that arrived while its listener was away, and then a message may repeat with the same event_id (unique while the account reads the same server and login). Observers filter on input.account and input.folder."
            },
            { "id": "email::message::watch",        "stability": "beta" },
            { "id": "email::message::unwatch",      "stability": "beta" },
            { "id": "email::message::watch-status", "stability": "beta" },
            {
                "id": "email::message::on-event",
                "stability": "beta",
                "private": true,
                "description": "Called when mail that email::message::watch looks for has arrived, and once when the watch ends by itself; observers name their watch in args {watch_id}."
            }
        ],
        "default_config": {
            "limits": {
                "max_attachment_bytes": 26214400,
                "max_recipients": 100,
                "send_timeout_ms": 30000,
                "imap_connect_timeout_ms": 15000,
                "max_catch_up_messages": 0,
                "poll_interval_ms": 60000,
                "max_watch_days": 30,
                "watch_grace_minutes": 60
            }
        }
    })
}
