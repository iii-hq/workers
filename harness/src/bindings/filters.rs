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
use serde_json::{Value, json};

/// How many known values one comparison may name for the engine.
const SHORT_LIST: usize = 8;
/// Comparisons that an absent path never matches.
const OF_A_VALUE: [&str; 8] = [
    "$eq", "$in", "$gt", "$gte", "$lt", "$lte", "$prefix", "$any",
];

/// The part of `filters` the engine may compare: every top-level path with
/// nothing but `$eq`, `$exists` or a short `$in`, and of another comparison
/// that the path is there. The rest only narrows it, so what the engine sends
/// is never too little.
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
    let there = |path: &str, compared: &Value| {
        !path.starts_with('$')
            && compared.as_object().is_some_and(|operators| {
                operators
                    .keys()
                    .any(|operator| OF_A_VALUE.contains(&operator.as_str()))
            })
    };
    Cow::Owned(
        paths
            .iter()
            .filter_map(|(path, compared)| match known(&(path, compared)) {
                true => Some((path.clone(), compared.clone())),
                false => there(path, compared).then(|| (path.clone(), json!({ "$exists": true }))),
            })
            .collect(),
    )
}

/// What an agent may know of whether an event matches its filters.
#[derive(Debug, PartialEq)]
pub enum Read {
    Matches,
    Differs,
    /// The source compared these with its call, and sent something else, where
    /// nothing says that they matched. That there is an event says it, so it
    /// is for who has nothing private in them.
    Unseen(Value),
}

/// Whether what the engine sent matches `filters` as the agent may read it:
/// `clean` is the call without private values. `as_sent`: the source sent the
/// event itself, maybe in a form of its own, so the call is not known here.
pub fn reads(filters: &Value, call: &Value, clean: &Value, as_sent: bool) -> Read {
    let matches = |filters: &Value, call: &Value| match Filter::parse(filters) {
        Ok(filter) => filter.matches(&Doc::from_value(call)),
        Err(error) => {
            tracing::warn!(%error, "an observer's filters cannot be read; its event is dropped");
            false
        }
    };
    if matches(filters, clean) {
        return Read::Matches;
    }
    let Value::Object(paths) = filters else {
        return Read::Differs;
    };
    // The engine sends what matches its part. An event that does not is not
    // the call it compared.
    if !as_sent || matches(&engines(filters), call) {
        return Read::Differs;
    }
    let mut unseen = Vec::new();
    for (path, compared) in paths {
        let one = json!({ path: compared });
        if matches(&one, clean) {
            continue;
        }
        if !path.starts_with('$') && matches(&engines(&one), call) {
            return Read::Differs;
        }
        unseen.push(json!([path, compared]));
    }
    Read::Unseen(Value::Array(unseen))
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
            let mut known = json!({ "input.scope": { "$eq": "orders" } });
            // Of a comparison with a value, only that there is one.
            if !path.starts_with('$') && compared != json!({ "$ne": "4831" }) {
                known[path] = json!({ "$exists": true });
            }
            assert_eq!(*engines(&filters), known, "{path}");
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
                    .map(|address| reads(&filters, &call(address), &clean, false));
                assert_eq!(answers[0], answers[1], "{filters}");
            }
        }
        // A right guess is not told either.
        let guess = json!({ "output.ship_to": { "$eq": "Rua das Gaivotas 1420" } });
        let address = call("Rua das Gaivotas 1420");
        assert_eq!(reads(&guess, &address, &clean, false), Read::Differs);
        assert_eq!(reads(&guess, &address, &clean, true), Read::Differs);
        // The rest of the call is compared as ever.
        let total = |least: u32| json!({ "output.total": { "$gte": least } });
        assert_eq!(reads(&total(500), &address, &clean, false), Read::Matches);
        assert_eq!(reads(&total(900), &address, &clean, false), Read::Differs);
    }

    /// A source that sends its events itself compares the filters with its
    /// call, and may send another thing: `http::on-request` the path of the
    /// route, `kanban::on-change` a ticket without its long parts.
    #[test]
    fn what_a_source_sends_in_a_form_of_its_own_still_arrives() {
        let sent = json!({ "status": "open", "total": 700 });
        let sent = json!({ "input": sent, "output": sent });
        let read = |filters: Value| reads(&filters, &sent, &sent, true);
        // The call had these; what was sent does not.
        for filters in [
            json!({ "input.method": { "$eq": "POST" } }),
            json!({ "input.note": { "$prefix": "urgent" } }),
            json!({ "input.note": { "$prefix": "urgent" }, "input.total": { "$gte": 500 } }),
            json!({ "caller.worker_name": { "$eq": "shop" }, "input.status": { "$ne": "done" } }),
            json!({ "input.method": { "$eq": "POST" }, "$or": [{ "input.note": { "$gte": "m" } }] }),
        ] {
            let Read::Unseen(unseen) = read(filters.clone()) else {
                panic!("{filters}: {:?}", read(filters.clone()));
            };
            assert!(!unseen.to_string().contains("total"), "{unseen}");
        }
        // What is there is compared here, and what the engine compared with
        // this very event was no other.
        for filters in [
            json!({ "input.note": { "$prefix": "urgent" }, "input.total": { "$gte": 900 } }),
            json!({ "input.total": { "$gte": 900 } }),
            json!({ "input.status": { "$ne": "open" } }),
        ] {
            assert_eq!(read(filters.clone()), Read::Differs, "{filters}");
        }
    }

    /// The same with a private value in it: neither the right guess nor a
    /// wrong one says which it was.
    #[test]
    fn a_form_of_its_own_says_nothing_of_what_is_cut_out_of_it() {
        let sent = |key: &str| json!({ "input": { "key": key }, "output": { "key": key } });
        let read = |compared: Value, key: &str| {
            let filters = json!({ "input.method": { "$eq": "POST" }, "input.key": compared });
            reads(&filters, &sent(key), &sent("[private]"), true)
        };
        for guess in [
            json!({ "$eq": "qy_live" }),
            json!({ "$in": ["a", "qy_live"] }),
        ] {
            assert_eq!(read(guess.clone(), "qy_live"), Read::Differs, "{guess}");
        }
        for guess in [json!({ "$gte": "q" }), json!({ "$lte": "q" })] {
            let answers = ["aa_live", "qy_live"].map(|key| read(guess.clone(), key));
            assert_eq!(answers[0], answers[1], "{guess}");
        }
    }
}
