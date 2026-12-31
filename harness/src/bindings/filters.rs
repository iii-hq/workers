//! The filters of what an agent observes, and who compares them.
//!
//! The engine compares a filter with the call as it was made, before
//! `harness::observer::deliver` cuts the private values out of it. An agent
//! that is told whether `output.ship_to` comes after "M" reads an address
//! letter by letter, from filters alone. So the engine gets the comparisons
//! that ask for one known value ([`engines`]), and the harness makes the
//! others itself, on what the agent may read ([`reads`]).

use std::borrow::Cow;

use iii_sdk::{Doc, Filter};
use serde_json::Value;

/// How many known values one comparison may name for the engine.
const SHORT_LIST: usize = 8;

/// The part of `filters` the engine may compare: every top-level path with
/// nothing but `$eq`, `$exists` or a short `$in`. The rest only narrows it,
/// so what the engine sends is never too little.
pub fn engines(filters: &Value) -> Cow<'_, Value> {
    let Value::Object(paths) = filters else {
        return Cow::Borrowed(filters);
    };
    let known = |(path, compared): &(&String, &Value)| {
        !path.starts_with('$')
            && compared.as_object().is_some_and(|operators| {
                operators
                    .iter()
                    .all(|(operator, operand)| match operator.as_str() {
                        "$eq" | "$exists" => true,
                        "$in" => operand
                            .as_array()
                            .is_some_and(|items| items.len() <= SHORT_LIST),
                        _ => false,
                    })
            })
    };
    if paths.iter().all(|path| known(&path)) {
        return Cow::Borrowed(filters);
    }
    Cow::Owned(
        paths
            .iter()
            .filter(known)
            .map(|(path, compared)| (path.clone(), compared.clone()))
            .collect(),
    )
}

/// Whether a call that the engine sent matches `filters` as the agent may
/// read it: `clean` is the call without private values.
pub fn reads(filters: &Value, call: &Value, clean: &Value) -> bool {
    let filter = match Filter::parse(filters) {
        Ok(filter) => filter,
        Err(error) => {
            tracing::warn!(%error, "an observer's filters cannot be read; its event is dropped");
            return false;
        }
    };
    let matches = |call: &Value| filter.matches(&Doc::from_value(call));
    match engines(filters) {
        // The engine compared it all. A source that sends its event in a
        // shape of its own compared it too, and here nothing matches.
        Cow::Borrowed(_) => matches(clean) || !matches(call),
        Cow::Owned(_) => matches(clean),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_engine_compares_only_known_values() {
        let whole = json!({
            "input.scope": { "$eq": "orders" },
            "input.key": { "$in": ["a", "b"] },
            "output.total": { "$exists": true },
        });
        assert_eq!(engines(&whole), Cow::Borrowed(&whole));
        assert_eq!(engines(&Value::Null), Cow::Borrowed(&Value::Null));
        let guesses: Vec<u32> = (0..5000).collect();
        for (path, compared) in [
            ("output.ship_to", json!({ "$gte": "M" })),
            ("output.ship_to", json!({ "$prefix": "Rua" })),
            ("output.pin", json!({ "$in": guesses })),
            ("output.pin", json!({ "$ne": "4831" })),
            ("output.pin", json!({ "$eq": 1, "$lt": 5 })),
            ("$or", json!([{ "output.ship_to": { "$gte": "M" } }])),
            ("$and", json!([{ "output.ship_to": { "$gte": "M" } }])),
            ("$not", json!({ "output.ship_to": { "$gte": "M" } })),
        ] {
            let filters = json!({ "input.scope": { "$eq": "orders" }, path: compared });
            assert_eq!(
                *engines(&filters),
                json!({ "input.scope": { "$eq": "orders" } }),
                "{path}"
            );
        }
    }

    /// The questions that read an address letter by letter, asked of what the
    /// agent may read, have one answer whatever the address is.
    #[test]
    fn a_filter_compares_what_the_agent_may_read() {
        let call = |address: &str| json!({ "input": { "id": 7 }, "output": { "ship_to": address, "total": 700 } });
        let clean = call("[private]");
        for from in b' '..=b'~' {
            for filters in [
                json!({ "output.ship_to": { "$gte": char::from(from).to_string() } }),
                json!({ "output.ship_to": { "$prefix": char::from(from).to_string() } }),
            ] {
                let answers = ["Avenida Central 9", "Rua das Gaivotas 1420"]
                    .map(|address| reads(&filters, &call(address), &clean));
                assert_eq!(answers[0], answers[1], "{filters}");
            }
        }
        // A right guess is not told either.
        let guess = json!({ "output.ship_to": { "$eq": "Rua das Gaivotas 1420" } });
        assert!(!reads(&guess, &call("Rua das Gaivotas 1420"), &clean));
        // The rest of the call is compared as ever.
        let total = |least: u32| json!({ "output.total": { "$gte": least } });
        assert!(reads(&total(500), &call("Rua das Gaivotas 1420"), &clean));
        assert!(!reads(&total(900), &call("Rua das Gaivotas 1420"), &clean));
    }

    #[test]
    fn what_a_source_compared_itself_is_not_compared_again() {
        // `http::on-request` and its like send a shape of their own.
        let sent = json!({ "input": { "body": 1 }, "output": { "body": 1 } });
        let filters = json!({ "input.method": { "$eq": "POST" } });
        assert!(reads(&filters, &sent, &sent));
    }
}
