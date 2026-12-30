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
                "id": "email::attention::deliver",
                "stability": "beta",
                "description": "Delivers an item that needs the person to the address the channel sends to; only the control plane may call it."
            },
            {
                "id": "email::attention::withdraw",
                "stability": "beta",
                "description": "Marks a delivered item as resolved elsewhere; only the control plane may call it."
            },
            {
                "id": "email::attention::status",
                "stability": "beta",
                "description": "Says whether the e-mail channel can deliver now and from which address; only the control plane may call it."
            },
            {
                "id": "email::inbound::reply",
                "stability": "beta",
                "description": "Sends the person's answer to a message this worker reported, from the same account; only the control plane may call it."
            },
            {
                "id": "email::on-new-mail",
                "stability": "beta",
                "private": true,
                "description": "Called once per message IMAP IDLE pushes to a configured (account, folder); observers filter on input.account and input.folder."
            }
        ],
        "default_config": {
            "limits": {
                "max_attachment_bytes": 26214400,
                "max_recipients": 100,
                "send_timeout_ms": 30000,
                "imap_connect_timeout_ms": 15000
            }
        }
    })
}
