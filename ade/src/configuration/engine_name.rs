use super::{IIIClient, Value, json, own_entries::register_own};

const MARK: &str = "engine-name";

fn entry() -> Value {
    json!({
        "id": "console-engine-name",
        "name": "Engine name",
        "description": "What every console calls this engine, unless a browser has a name of its own for it. Set in Settings › Engines.",
        "initial_value": null,
        "metadata": { "iii_console": MARK },
        "schema": {
            "type": ["string", "null"],
            "maxLength": 64,
            "default": null
        }
    })
}

pub async fn register_engine_name(iii: &IIIClient) -> Result<(), String> {
    register_own(iii, MARK, [entry()]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_without_a_name() {
        let entry = entry();
        assert_eq!(entry["initial_value"], Value::Null);
        assert_eq!(entry["metadata"]["iii_console"], MARK);
    }
}
