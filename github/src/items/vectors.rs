//! The shared schema and vectors of the format, for the tests of this worker's
//! real answers. `docs/sops/items-for-pages.md` says how any worker runs them.

use std::collections::BTreeSet;

use chrono::DateTime;
use serde_json::Value;

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

pub(super) fn vectors() -> Value {
    parsed(include_str!(
        "../../../docs/sops/items-for-pages/vectors.json"
    ))
}

pub(super) fn schema() -> Value {
    parsed(include_str!(
        "../../../docs/sops/items-for-pages/schema.json"
    ))
}

/// The answers that `right` and `wrong` are about, each by its definition.
pub(super) const ANSWERS: &[&str] = &[
    "sources",
    "list",
    "on_change",
    "read",
    "files",
    "file",
    "choices",
    "reports",
    "report",
];

/// The cases of one table. Without any its test would be green for nothing.
pub(super) fn cases(table: &str) -> Vec<Value> {
    let table_of = &vectors()[table];
    let all = table_of["cases"].as_array().or(table_of.as_array());
    let all = all.cloned().unwrap_or_default();
    assert!(!all.is_empty(), "nothing in {table}");
    all
}

fn is(kind: &str, value: &Value) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "integer" => value.is_u64() || value.is_i64(),
        other => panic!("teach this test the type {other}"),
    }
}

/// As much of JSON Schema as the shared one uses. A word that is not known here
/// stops the test: nothing in the schema is passed over.
fn fits(root: &Value, rule: &Value, value: &Value, at: &str, wrong: &mut Vec<String>) {
    let rule = rule.as_object();
    let rule = rule.unwrap_or_else(|| panic!("the schema has nothing for {at}"));
    for (word, says) in rule {
        let list = || says.as_array().unwrap();
        let holds = match word.as_str() {
            "description" => true,
            "$ref" => {
                let to = says.as_str().unwrap().trim_start_matches('#');
                fits(root, root.pointer(to).unwrap(), value, at, wrong);
                true
            }
            "type" => is(says.as_str().unwrap(), value),
            "enum" => list().contains(value),
            "anyOf" => list().iter().any(|one| {
                let mut misfits = Vec::new();
                fits(root, one, value, at, &mut misfits);
                misfits.is_empty()
            }),
            "minLength" => value
                .as_str()
                .is_none_or(|text| text.chars().count() as u64 >= says.as_u64().unwrap()),
            "minimum" => value.as_f64().is_none_or(|n| n >= says.as_f64().unwrap()),
            "format" => {
                assert_eq!(says, "date-time");
                value
                    .as_str()
                    .is_none_or(|text| DateTime::parse_from_rfc3339(text).is_ok())
            }
            "required" => value.as_object().is_none_or(|own| {
                let has = |field: &Value| own.contains_key(field.as_str().unwrap());
                list().iter().all(has)
            }),
            "properties" => {
                for (field, rule) in says.as_object().unwrap() {
                    if let Some(value) = value.get(field) {
                        fits(root, rule, value, &format!("{at}/{field}"), wrong);
                    }
                }
                true
            }
            "items" => {
                for (n, one) in value.as_array().into_iter().flatten().enumerate() {
                    fits(root, says, one, &format!("{at}/{n}"), wrong);
                }
                true
            }
            other => panic!("teach this test `{other}` of the schema"),
        };
        if !holds {
            wrong.push(format!("{at}: {value} against {word} {says}"));
        }
    }
}

/// `kind:host/scope#key` of what a row says of itself.
pub(super) fn address(row: &Value) -> String {
    let of = |field: &str| row[field].as_str().unwrap_or_default();
    let (kind, host) = (of("kind"), of("host"));
    format!("{kind}:{host}/{}#{}", of("scope"), of("key")).to_lowercase()
}

/// An id that stands alone.
fn is_id(id: &str) -> bool {
    let parts = id.split_once(':').and_then(|(kind, rest)| {
        let (place, key) = rest.split_once('#')?;
        Some((kind, place.split_once('/')?, key))
    });
    let known = |kind: &str| matches!(kind, "pull_request" | "issue");
    id == id.to_lowercase()
        && parts.is_some_and(|(kind, (host, scope), key)| {
            known(kind) && !host.is_empty() && !scope.is_empty() && !key.is_empty()
        })
}

fn is_colour(text: &str) -> bool {
    let digits = text.strip_prefix('#').unwrap_or_default();
    digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

type Wrong = Vec<(&'static str, String)>;

fn row(row: &Value, wrong: &mut Wrong) {
    let id = &row["id"];
    if *id != address(row) {
        wrong.push(("id", format!("{id} is {}", address(row))));
    }
    let checks = &row["checks"];
    let of = |field: &str| checks[field].as_u64().unwrap_or_default();
    if of("total") != of("passed") + of("failed") + of("running") {
        wrong.push(("sum", checks.to_string()));
    }
    for label in row["labels"].as_array().into_iter().flatten() {
        if label["color"].as_str().is_some_and(|c| !is_colour(c)) {
            wrong.push(("colour", label.to_string()));
        }
    }
}

/// The fields that hold a time, wherever they are.
const TIMES: [&str; 6] = [
    "at",
    "since",
    "read_at",
    "retry_at",
    "created_at",
    "updated_at",
];

fn times(value: &Value, wrong: &mut Wrong) {
    match value {
        Value::Array(all) => all.iter().for_each(|one| times(one, wrong)),
        Value::Object(all) => {
            for (field, value) in all {
                let text = value.as_str().filter(|_| TIMES.contains(&field.as_str()));
                let time = text.and_then(|text| DateTime::parse_from_rfc3339(text).ok());
                if time.is_some_and(|time| time.offset().local_minus_utc() != 0) {
                    wrong.push(("utc", format!("{field}: {value}")));
                }
                times(value, wrong);
            }
        }
        _ => {}
    }
}

/// These ask the person first, whatever the service.
const ASKS: [&str; 6] = [
    "merge",
    "auto_merge",
    "revert",
    "delete_branch",
    "delete",
    "rerun_check",
];

fn action(action: &Value, wrong: &mut Wrong) {
    let name = action["action"].as_str().unwrap_or_default();
    let mut say = |rule| wrong.push((rule, action.to_string()));
    if ASKS.contains(&name) && action["asks"] != true {
        say("asks");
    }
    let needs = action["needs"].as_array().cloned().unwrap_or_default();
    let mut choices = action["choices"].as_array().into_iter().flatten();
    if needs.is_empty() && choices.any(|choice| choice["input"].is_null()) {
        say("choice");
    }
    let is_fixed = |need: &Value| {
        let field = need["field"].as_str().unwrap_or_default();
        let at = format!("/{}", field.replace('.', "/"));
        action["input"].pointer(&at).is_some()
    };
    if needs.iter().any(is_fixed) {
        say("fixed");
    }
}

/// Whether one of these takes a new text in place of the one there is.
fn replaces_a_text(can: &Value) -> bool {
    can.as_array().into_iter().flatten().any(|action| {
        let mut needs = action["needs"].as_array().into_iter().flatten();
        let text = |field: &Value| ["body", "description", "text"].iter().any(|t| field == t);
        let takes = needs.any(|need| text(&need["field"]));
        action["action"] == "edit" && action["blocked"].is_null() && takes
    })
}

/// The actions of an item and of everything in it.
fn actions(value: &Value, wrong: &mut Wrong) {
    if value["function_id"].is_string() {
        action(value, wrong);
    }
    if value["body"]["cut"] == true && replaces_a_text(&value["can"]) {
        wrong.push(("cut", value["can"].to_string()));
    }
    match value {
        Value::Array(all) => all.iter().for_each(|one| actions(one, wrong)),
        Value::Object(all) => all.values().for_each(|one| actions(one, wrong)),
        _ => {}
    }
}

/// What `answer` breaks of the format: the rule, and what is wrong. `name` is
/// that of its definition in the schema.
pub(super) fn broken(name: &str, answer: &Value) -> Wrong {
    let schema = schema();
    let mut misfits = Vec::new();
    let definition = &schema["definitions"][name];
    fits(&schema, definition, answer, name, &mut misfits);
    let mut wrong: Wrong = misfits.into_iter().map(|why| ("schema", why)).collect();
    let mut once = BTreeSet::new();
    for item in answer["items"].as_array().into_iter().flatten() {
        if let Some(id) = item.as_str() {
            // An event has the ids alone.
            if !is_id(id) {
                wrong.push(("id", id.to_string()));
            }
            continue;
        }
        row(item, &mut wrong);
        if !once.insert(item["id"].to_string()) {
            wrong.push(("once", item["id"].to_string()));
        }
    }
    if answer["item"].is_object() {
        row(&answer["item"], &mut wrong);
    }
    for file in answer["files"].as_array().into_iter().flatten() {
        if file["patch"].is_string() && file["no_patch"].is_string() {
            wrong.push(("patch", file["path"].to_string()));
        }
    }
    actions(answer, &mut wrong);
    times(answer, &mut wrong);
    wrong
}

pub(super) fn holds(name: &str, answer: &Value) {
    let wrong = broken(name, answer);
    assert!(wrong.is_empty(), "{name}: {wrong:#?}\n{answer:#}");
}

/// `answer` with what a case puts into it, or takes out.
fn changed(answer: &Value, case: &Value) -> Value {
    let mut new = answer.clone();
    let (to, last) = case["at"].as_str().unwrap().rsplit_once('/').unwrap();
    let put = match case["copy"].as_str() {
        Some(from) => answer.pointer(from).unwrap().clone(),
        None => case["put"].clone(),
    };
    let to = new.pointer_mut(to);
    match to.unwrap_or_else(|| panic!("no place for {case}")) {
        Value::Array(all) => all[last.parse::<usize>().unwrap()] = put,
        Value::Object(all) => {
            if case["take"] == true {
                all.remove(last);
            } else {
                all.insert(last.to_string(), put);
            }
        }
        other => panic!("{case} goes into {other}"),
    }
    new
}

/// The answers in `right` hold. Each in `wrong` breaks the rule that it names
/// and no other: without that rule it would go through, and this would fail.
pub(super) fn tells_right_from_wrong(name: &str, answer: &Value) {
    assert!(ANSWERS.contains(&name), "{name} is not in ANSWERS");
    holds(name, answer);
    let of = |table: &str| -> Vec<Value> {
        let all = cases(table).into_iter();
        let all: Vec<Value> = all.filter(|case| case["in"] == name).collect();
        assert!(!all.is_empty(), "no {table} answer of {name}");
        all
    };
    for case in of("right") {
        let wrong = broken(name, &changed(answer, &case));
        assert!(wrong.is_empty(), "{}: {wrong:#?}", case["name"]);
    }
    for case in of("wrong") {
        let wrong = broken(name, &changed(answer, &case));
        let rules: BTreeSet<&str> = wrong.iter().map(|(rule, _)| *rule).collect();
        let breaks = BTreeSet::from([case["breaks"].as_str().unwrap()]);
        assert_eq!(rules, breaks, "{}: {wrong:#?}", case["name"]);
    }
}
