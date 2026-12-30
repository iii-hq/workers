use super::{IIIClient, Value, json, own_entries::register_own};

// The engine replaces whole values. Give each choice its own entry so two
// browsers can edit different fields without overwriting each other.
fn entries() -> [Value; 2] {
    [
        ("console-date-format", "Date format", json!(["system", "dmy-dot", "dmy", "mdy", "ymd"])),
        ("console-clock-format", "Time format", json!(["system", "12h", "24h"])),
    ].map(|(id, name, choices)| json!({
        "id": id,
        "name": name,
        "description": "Display preference for all browsers on this engine. Set in General settings.",
        "initial_value": "system",
        "metadata": { "iii_console": "date-time" },
        "schema": {
            "type": "string",
            "enum": choices,
            "default": "system"
        }
    }))
}

pub async fn register_date_time(iii: &IIIClient) -> Result<(), String> {
    register_own(iii, "date-time", entries()).await
}
