//! Which argument values reach the policy function. A value is withheld
//! when its key names a credential ([`redact_secrets`]) or when the called
//! function's own contract marks it: a property of its registered
//! `request_format` with `"writeOnly": true`, JSON Schema's mark for a value
//! a caller sends and nothing returns, as `secrets::set` marks its `value`.
//! When the contract cannot be read, every argument value is withheld.
//!
//! A `true`, `false` or `null` stays, as under a credential-named key: it is
//! a switch, not a credential.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};

use crate::redact::{REDACTED, is_credential_key, redact_secrets};

/// Ceiling on schema nesting and `$ref` hops, and on how deep the walk goes
/// into the arguments: past it the walk gives up, and every value is
/// withheld, as for a contract that cannot be read.
const MAX_DEPTH: usize = 64;

/// Most steps one walk takes, a step being a schema node visited or a value
/// walked under a subschema. A contract is any worker's to register, and a
/// `$ref` cycle inside a combinator multiplies the views at every level, as
/// a padded argument multiplies the values: past this many the walk gives
/// up, and every value is withheld, as for a contract that cannot be read.
const MAX_STEPS: usize = 100_000;

/// The longest `$ref` the walk resolves; a longer one makes it give up.
const MAX_REF_LEN: usize = 512;

/// Keywords whose subschemas the walk does not follow. A contract that uses
/// one and marks anything `writeOnly` is not read: every value is withheld.
const UNFOLLOWED: [&str; 14] = [
    "$dynamicRef",
    "$recursiveRef",
    "contains",
    "contentSchema",
    "propertyNames",
    "patternProperties",
    "prefixItems",
    "if",
    "then",
    "else",
    "dependentSchemas",
    "dependencies",
    "unevaluatedProperties",
    "unevaluatedItems",
];

/// What the gate learned of the called function's contract.
#[derive(Debug, Clone, PartialEq)]
pub enum Contract {
    /// Its `request_format`; `None` when it registered none.
    Read(Option<Value>),
    /// The lookup failed or ran out of time.
    Unread,
}

/// The arguments withheld because the contract marks them, or all of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Withheld {
    all: bool,
    keys: BTreeSet<String>,
}

impl Withheld {
    fn everything() -> Self {
        Self {
            all: true,
            keys: BTreeSet::new(),
        }
    }

    /// Whether every argument value was withheld (the contract was not read).
    pub fn is_everything(&self) -> bool {
        self.all
    }

    /// Whether a field a policy names (`matched_constraint.field`, free text
    /// such as `password`, `args.value`, `/headers/authorization` or `API
    /// key`) is a credential: any word of it, or all of it run together,
    /// names one or is a key the contract marks. With the contract unread,
    /// every field is.
    pub fn covers(&self, field: &str) -> bool {
        if self.all {
            return true;
        }
        let words: Vec<&str> = field
            .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        let together: String = words.concat();
        let whole = field.trim().to_lowercase();
        // The same path with a quoted bracket part (`args["card number"]`)
        // written as a dotted one.
        let dotted = unquoted(&whole);
        // A marked key may come with a path before it (`args.card number`).
        let ends_in_key = self.keys.iter().any(|key| {
            let key = unquoted(key);
            [&whole, &dotted].into_iter().any(|path| {
                *path == key
                    || path
                        .strip_suffix(key.as_str())
                        .is_some_and(|before| before.ends_with(['.', '/', '[', '"', '\'', ' ']))
            })
        });
        ends_in_key
            || is_credential_key(&together)
            || self.keys.contains(&together.to_lowercase())
            || words
                .iter()
                .any(|word| is_credential_key(word) || self.keys.contains(&word.to_lowercase()))
    }
}

/// A path with its bracket parts written as dotted ones, quotes and the
/// spaces inside brackets dropped (`args[ "card number" ]` as
/// `args.card number`).
fn unquoted(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '[' => {
                out.push('.');
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            ']' => {
                while out.ends_with(char::is_whitespace) {
                    out.pop();
                }
            }
            '"' | '\'' => {}
            other => out.push(other),
        }
    }
    out
}

/// `args` as the policy may see them, and what was withheld by contract.
pub fn for_policy(args: &Value, contract: &Contract) -> (Value, Withheld) {
    match contract {
        Contract::Unread => (withhold_all(args), Withheld::everything()),
        Contract::Read(None) => (redact_secrets(args), Withheld::default()),
        // A schema that is neither an object nor a boolean cannot be read.
        Contract::Read(Some(schema)) if !(schema.is_object() || schema.is_boolean()) => {
            (withhold_all(args), Withheld::everything())
        }
        Contract::Read(Some(schema)) => {
            // The scans and the walk share one budget of steps: a schema too
            // large to scan is one the gate cannot read.
            let mut steps = 0;
            match marks_anything(schema, &mut steps) {
                Err(GaveUp) => return (withhold_all(args), Withheld::everything()),
                // Nothing marked anywhere: nothing to walk for. `$ref` only
                // points inside the same document, so a plain scan settles it.
                Ok(false) => return (redact_secrets(args), Withheld::default()),
                Ok(true) => {}
            }
            let mut walk = Walk {
                root: schema,
                steps,
                keys: BTreeSet::new(),
                marked: 0,
                refs: HashMap::new(),
            };
            let walked = match uses_unfollowed_marks(schema, &mut walk.steps) {
                Err(GaveUp) | Ok(true) => Err(GaveUp),
                Ok(false) => walk
                    .root_marked()
                    .and_then(|marked| if marked { Err(GaveUp) } else { Ok(()) })
                    .and_then(|()| walk.withhold_marked(args.clone(), schema, 0)),
            };
            match walked {
                Ok(marked) => (
                    redact_secrets(&marked),
                    Withheld {
                        all: false,
                        keys: walk.keys,
                    },
                ),
                Err(GaveUp) => (withhold_all(args), Withheld::everything()),
            }
        }
    }
}

fn kept_whole(value: &Value) -> bool {
    matches!(value, Value::Bool(_) | Value::Null)
}

fn withheld(value: &Value) -> Value {
    if kept_whole(value) {
        value.clone()
    } else {
        Value::String(REDACTED.to_string())
    }
}

/// Every argument's value withheld, its key kept.
fn withhold_all(args: &Value) -> Value {
    match args {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), withheld(value)))
                .collect(),
        ),
        other => withheld(other),
    }
}

/// `text` with its `%XX` escapes decoded, as a URI fragment is; `None` when
/// an escape is malformed or the bytes are not UTF-8.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            // Two hex digits exactly: `from_str_radix` alone would take `+1`.
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `writeOnly: true` may apply anywhere in `schema`: it appears,
/// data included, or a reference leaves the document (where the walk cannot
/// look, so it gives up there).
/// Every node counts one of `steps`; past [`MAX_STEPS`] the scan gives up.
fn marks_anything(schema: &Value, steps: &mut usize) -> Result<bool, GaveUp> {
    step(steps)?;
    Ok(match schema {
        Value::Object(fields) => {
            for (key, child) in fields {
                if (key == "writeOnly" && child == &Value::Bool(true))
                    || (matches!(key.as_str(), "$ref" | "$dynamicRef" | "$recursiveRef")
                        && child
                            .as_str()
                            .is_some_and(|reference| !reference.starts_with('#')))
                    || marks_anything(child, steps)?
                {
                    return Ok(true);
                }
            }
            false
        }
        Value::Array(items) => {
            for item in items {
                if marks_anything(item, steps)? {
                    return Ok(true);
                }
            }
            false
        }
        _ => false,
    })
}

/// Counts one step of a scan against [`MAX_STEPS`].
fn step(steps: &mut usize) -> Result<(), GaveUp> {
    *steps = steps.saturating_add(1);
    if *steps > MAX_STEPS {
        Err(GaveUp)
    } else {
        Ok(())
    }
}

/// Whether `args` holds anything that could be withheld: anything but a
/// `true`, `false` or `null` at the top. A nested object or array may carry
/// a credential in its keys, so only a call of top-level switches and nulls
/// needs no contract.
pub fn holds_values(args: &Value) -> bool {
    match args {
        Value::Object(fields) => fields.values().any(|value| !kept_whole(value)),
        other => !kept_whole(other),
    }
}

/// Whether `schema` marks anything `writeOnly` and uses a keyword the walk
/// does not follow (or `items` as a list), anywhere. Only keyword positions
/// count: the names under `properties` are property names, and `const`,
/// `default`, `enum` and `examples` hold data, not schemas.
/// Every node counts one of `steps`, as in [`marks_anything`].
fn uses_unfollowed_marks(schema: &Value, steps: &mut usize) -> Result<bool, GaveUp> {
    const DATA: [&str; 4] = ["const", "default", "enum", "examples"];
    /// `value` is a schema: its keys are keywords.
    fn schema_at(
        value: &Value,
        nested: bool,
        marks: &mut bool,
        unfollowed: &mut bool,
        steps: &mut usize,
    ) -> Result<(), GaveUp> {
        step(steps)?;
        let Value::Object(fields) = value else {
            return Ok(());
        };
        for (key, child) in fields {
            // Every field counts, a scalar one included.
            step(steps)?;
            // A nested `$id` starts another document, which `$ref`s resolved
            // against the root would not reach.
            if nested && key == "$id" {
                *unfollowed = true;
            }
            if key == "writeOnly" && child == &Value::Bool(true) {
                *marks = true;
            }
            // A reference out of the document may mark anything: wherever it
            // sits, the walk cannot follow it.
            if matches!(key.as_str(), "$ref" | "$dynamicRef" | "$recursiveRef")
                && child
                    .as_str()
                    .is_some_and(|reference| !reference.starts_with('#'))
            {
                *marks = true;
                *unfollowed = true;
            }
            if UNFOLLOWED.contains(&key.as_str()) || (key == "items" && child.is_array()) {
                *unfollowed = true;
            }
            if DATA.contains(&key.as_str()) {
                continue;
            }
            match (key.as_str(), child) {
                // Maps of name to schema: the names are not keywords.
                (
                    "properties" | "patternProperties" | "definitions" | "$defs"
                    | "dependentSchemas" | "dependencies",
                    Value::Object(named),
                ) => {
                    for sub in named.values() {
                        schema_at(sub, true, marks, unfollowed, steps)?;
                    }
                }
                (_, Value::Array(items)) => {
                    for sub in items {
                        schema_at(sub, true, marks, unfollowed, steps)?;
                    }
                }
                (_, Value::Object(_)) => schema_at(child, true, marks, unfollowed, steps)?,
                _ => {}
            }
        }
        Ok(())
    }
    let (mut marks, mut unfollowed) = (false, false);
    schema_at(schema, false, &mut marks, &mut unfollowed, steps)?;
    Ok(marks && unfollowed)
}

/// Whether a `$ref` points into data (`const`, `default`, `enum`,
/// `examples`) or at a map of names (`properties`, `$defs`, …), where the
/// walk would read data or names as keywords.
fn points_off_schemas(reference: &str) -> bool {
    const DATA: [&str; 4] = ["const", "default", "enum", "examples"];
    const NAME_MAPS: [&str; 6] = [
        "properties",
        "patternProperties",
        "definitions",
        "$defs",
        "dependentSchemas",
        "dependencies",
    ];
    // A segment right after a map of names is a name (`#/definitions/default`
    // names a schema), not a keyword; an empty one too (`#/definitions//x`
    // names the schema called ``).
    let mut after_names = false;
    let mut last_is_names = false;
    for segment in reference.trim_start_matches('#').split('/').skip(1) {
        if after_names {
            after_names = false;
            last_is_names = false;
            continue;
        }
        if DATA.contains(&segment) {
            return true;
        }
        after_names = NAME_MAPS.contains(&segment);
        last_is_names = after_names;
    }
    last_is_names
}

/// The walk gave up: too many steps, too deep, or a `$ref` it cannot resolve.
struct GaveUp;

/// One walk of a contract alongside the arguments, within [`MAX_STEPS`].
struct Walk<'a> {
    root: &'a Value,
    steps: usize,
    keys: BTreeSet<String>,
    /// How many values a mark withheld so far, so a key whose value holds
    /// one anywhere inside is recorded too.
    marked: usize,
    /// Each `$ref` resolved once per walk.
    refs: HashMap<&'a str, &'a Value>,
}

impl<'a> Walk<'a> {
    /// A contract whose whole request is marked withholds everything.
    fn root_marked(&mut self) -> Result<bool, GaveUp> {
        self.write_only(self.root)
    }

    /// Counts one step; past [`MAX_STEPS`] the walk gives up.
    fn step(&mut self) -> Result<(), GaveUp> {
        self.charge(1)
    }

    /// Counts `steps` steps at once; past [`MAX_STEPS`] the walk gives up.
    fn charge(&mut self, steps: usize) -> Result<(), GaveUp> {
        self.steps = self.steps.saturating_add(steps);
        if self.steps > MAX_STEPS {
            Err(GaveUp)
        } else {
            Ok(())
        }
    }

    /// `value` with every value `schema` marks `writeOnly` withheld,
    /// recording the keys it withheld. Values are moved, never copied.
    fn withhold_marked(
        &mut self,
        value: Value,
        schema: &'a Value,
        depth: usize,
    ) -> Result<Value, GaveUp> {
        if depth >= MAX_DEPTH {
            return Err(GaveUp);
        }
        self.step()?;
        match value {
            Value::Object(fields) => {
                let views = self.views(schema)?;
                let mut out = Map::new();
                for (key, field) in fields {
                    // Matching a key against every view is the walk's work too:
                    // it costs a step per view.
                    self.charge(views.len().max(1))?;
                    let subs: Vec<&'a Value> = views
                        .iter()
                        .filter_map(|view| {
                            view.get("properties")
                                .and_then(|properties| properties.get(&key))
                                .or_else(|| {
                                    view.get("additionalProperties").filter(|a| a.is_object())
                                })
                        })
                        .collect();
                    let before = self.marked;
                    let kept = self.one(field, &subs, depth)?;
                    if self.marked > before {
                        self.keys.insert(key.to_lowercase());
                    }
                    out.insert(key, kept.value);
                }
                Ok(Value::Object(out))
            }
            Value::Array(items) => {
                let views = self.views(schema)?;
                let subs: Vec<&'a Value> = views
                    .iter()
                    .filter_map(|view| view.get("items").filter(|items| items.is_object()))
                    .collect();
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    self.charge(views.len().max(1))?;
                    out.push(self.one(item, &subs, depth)?.value);
                }
                Ok(Value::Array(out))
            }
            other => Ok(other),
        }
    }

    /// One value under the subschemas that describe it.
    fn one(&mut self, value: Value, subs: &[&'a Value], depth: usize) -> Result<Kept, GaveUp> {
        if !kept_whole(&value) {
            for sub in subs {
                if self.write_only(sub)? {
                    self.marked += 1;
                    return Ok(Kept {
                        value: withheld(&value),
                    });
                }
            }
        }
        let mut value = value;
        for sub in subs {
            value = self.withhold_marked(value, sub, depth + 1)?;
        }
        Ok(Kept { value })
    }

    /// Whether `schema`, or a schema it refers to or combines, is `writeOnly`.
    fn write_only(&mut self, schema: &'a Value) -> Result<bool, GaveUp> {
        Ok(self
            .views(schema)?
            .iter()
            .any(|view| view.get("writeOnly") == Some(&Value::Bool(true))))
    }

    /// `schema` with its `$ref` followed, and every branch of its `allOf`,
    /// `anyOf` and `oneOf`, each node once: a value is withheld when any of
    /// them marks it.
    fn views(&mut self, schema: &'a Value) -> Result<Vec<&'a Value>, GaveUp> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.collect_views(schema, 0, &mut seen, &mut out)?;
        Ok(out)
    }

    fn collect_views(
        &mut self,
        schema: &'a Value,
        depth: usize,
        seen: &mut HashSet<*const Value>,
        out: &mut Vec<&'a Value>,
    ) -> Result<(), GaveUp> {
        if depth >= MAX_DEPTH {
            return Err(GaveUp);
        }
        // Every branch costs a step, an object or not: `views` iterates them all.
        self.step()?;
        if !schema.is_object() || !seen.insert(std::ptr::from_ref(schema)) {
            return Ok(());
        }
        out.push(schema);
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            // A reference the walk cannot resolve might hide a mark; a long
            // one costs as much as it is long, so past a cap it gives up too.
            if reference.len() > MAX_REF_LEN {
                return Err(GaveUp);
            }
            // A fragment is URI-encoded: `#/$defs/Secret%20Value` names
            // `Secret Value`. One that does not decode cannot be followed.
            let decoded = reference
                .strip_prefix('#')
                .and_then(percent_decoded)
                .map(|pointer| format!("#{pointer}"))
                .ok_or(GaveUp)?;
            if points_off_schemas(&decoded) {
                return Err(GaveUp);
            }
            let target = match self.refs.get(reference) {
                Some(target) => *target,
                None => {
                    let target = decoded
                        .strip_prefix('#')
                        .and_then(|pointer| self.root.pointer(pointer))
                        .ok_or(GaveUp)?;
                    self.refs.insert(reference, target);
                    target
                }
            };
            self.collect_views(target, depth + 1, seen, out)?;
        }
        for combinator in ["allOf", "anyOf", "oneOf"] {
            if let Some(branches) = schema.get(combinator).and_then(Value::as_array) {
                for branch in branches {
                    self.collect_views(branch, depth + 1, seen, out)?;
                }
            }
        }
        Ok(())
    }
}

/// A value after the walk.
struct Kept {
    value: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `secrets::set`'s `request_format`, as the secrets worker registers it:
    /// its credential sits under the plain key `value`, which no name rule
    /// catches.
    fn secrets_set_contract() -> Value {
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "title": "SetRequest",
            "type": "object",
            "required": ["name", "value"],
            "properties": {
                "name": { "type": "string" },
                "value": { "type": "string", "writeOnly": true },
                "store": { "$ref": "#/definitions/StoreKind" },
                "consumers": { "type": ["array", "null"], "items": { "type": "string" } },
            },
            "definitions": { "StoreKind": { "type": "string", "enum": ["vault", "env"] } },
        })
    }

    #[test]
    fn secrets_set_never_sends_its_value() {
        let args = json!({ "name": "GITHUB_PAT", "value": "ghp-marker", "consumers": ["github"] });
        let (sent, withheld) = for_policy(&args, &Contract::Read(Some(secrets_set_contract())));
        assert_eq!(
            sent,
            json!({ "name": "GITHUB_PAT", "value": "<redacted>", "consumers": ["github"] })
        );
        assert!(!sent.to_string().contains("ghp-marker"));
        assert!(withheld.covers("value"));
        assert!(withheld.covers("args.value"));
        assert!(!withheld.covers("name"));
        // Without the contract's mark the plain key would go through whole.
        let (unmarked, _) = for_policy(&args, &Contract::Read(None));
        assert_eq!(unmarked["value"], json!("ghp-marker"));
    }

    #[test]
    fn a_contract_that_cannot_be_read_withholds_every_value() {
        let args = json!({ "name": "GITHUB_PAT", "value": "ghp-marker", "force": true });
        let (sent, withheld) = for_policy(&args, &Contract::Unread);
        assert_eq!(
            sent,
            json!({ "name": "<redacted>", "value": "<redacted>", "force": true })
        );
        assert!(withheld.covers("anything"));
    }

    /// The scans before the walk count against the same budget: a schema
    /// too wide to scan is one the gate cannot read, so every value is
    /// withheld rather than the contract taken as marking nothing.
    #[test]
    fn a_schema_too_wide_to_scan_withholds_every_value() {
        let properties: serde_json::Map<String, Value> = (0..=MAX_STEPS)
            .map(|n| (format!("p{n}"), json!({ "type": "string" })))
            .collect();
        let contract = Contract::Read(Some(json!({ "type": "object", "properties": properties })));
        let (sent, withheld) = for_policy(&json!({ "to": "a" }), &contract);
        assert_eq!(sent, json!({ "to": "<redacted>" }));
        assert!(withheld.covers("anything"));
    }

    /// A `$ref` fragment is URI-encoded: `%20` names a space, so the marked
    /// `Secret Value` is reached, and a literal `Secret%20Value` is not.
    #[test]
    fn a_ref_fragment_is_percent_decoded() {
        let contract = Contract::Read(Some(json!({
            "properties": { "value": { "$ref": "#/$defs/Secret%20Value" } },
            "$defs": {
                "Secret Value": { "type": "string", "writeOnly": true },
                "Secret%20Value": { "type": "string" },
            },
        })));
        let (sent, _) = for_policy(&json!({ "value": "s3cret-marker" }), &contract);
        assert_eq!(sent, json!({ "value": "<redacted>" }));
        // A malformed escape cannot be followed: every value is withheld.
        let broken = Contract::Read(Some(json!({
            "properties": { "value": { "$ref": "#/$defs/Bad%2" } },
            "$defs": { "x": { "writeOnly": true } },
        })));
        let (sent, withheld) = for_policy(&json!({ "value": "a", "other": "b" }), &broken);
        assert_eq!(
            sent,
            json!({ "value": "<redacted>", "other": "<redacted>" })
        );
        assert!(withheld.covers("anything"));
        assert_eq!(percent_decoded("a%2Fb"), Some("a/b".into()));
        assert_eq!(percent_decoded("%ZZ"), None);
        assert_eq!(percent_decoded("a%+1"), None);
        assert_eq!(percent_decoded("%c3%A9"), Some("é".into()));
    }

    /// The second scan charges every field it reads, scalar ones too: an
    /// early mark ends the first scan, and many scalar fields after it still
    /// run out the budget, which withholds every value.
    #[test]
    fn scalar_fields_count_against_the_budget() {
        let mut schema = serde_json::Map::new();
        schema.insert("$defs".into(), json!({ "a": { "writeOnly": true } }));
        for n in 0..=MAX_STEPS {
            schema.insert(format!("x-{n}"), json!(1));
        }
        let (sent, withheld) = for_policy(
            &json!({ "to": "a" }),
            &Contract::Read(Some(Value::Object(schema))),
        );
        assert_eq!(sent, json!({ "to": "<redacted>" }));
        assert!(withheld.covers("anything"));
    }

    #[test]
    fn marks_are_found_through_refs_combinators_nesting_and_arrays() {
        let contract = json!({
            "type": "object",
            "properties": {
                "account": { "$ref": "#/definitions/Account" },
                "headers": {
                    "type": "array",
                    "items": { "type": "object", "properties": { "v": { "writeOnly": true } } },
                },
                "expected": { "anyOf": [{ "$ref": "#/definitions/Secret" }, { "type": "null" }] },
                "loop": { "$ref": "#/definitions/Loop" },
            },
            "definitions": {
                "Account": { "type": "object", "properties": { "pin": { "allOf": [{ "writeOnly": true }] } } },
                "Secret": { "type": "string", "writeOnly": true },
                "Loop": { "$ref": "#/definitions/Loop" },
            },
        });
        let args = json!({
            "account": { "pin": 1234, "user": "me" },
            "headers": [{ "v": "h-marker", "k": "x" }],
            "expected": "e-marker",
            "loop": "kept",
        });
        let (sent, withheld) = for_policy(&args, &Contract::Read(Some(contract)));
        assert_eq!(
            sent,
            json!({
                "account": { "pin": "<redacted>", "user": "me" },
                "headers": [{ "v": "<redacted>", "k": "x" }],
                "expected": "<redacted>",
                "loop": "kept",
            })
        );
        assert!(withheld.covers("account.pin"));
        assert!(withheld.covers("headers[0].v"));
        assert!(withheld.covers("expected"));
    }

    #[test]
    fn a_switch_under_a_marked_key_stays() {
        let contract = json!({ "properties": { "value": { "writeOnly": true } } });
        let (sent, withheld) =
            for_policy(&json!({ "value": null }), &Contract::Read(Some(contract)));
        assert_eq!(sent, json!({ "value": null }));
        assert!(!withheld.covers("value"));
    }

    #[test]
    fn a_credential_named_field_is_covered_in_any_path_form() {
        let none = Withheld::default();
        for field in [
            "password",
            "args.password",
            "/args/apiKey",
            "headers[\"authorization\"]",
        ] {
            assert!(none.covers(field), "{field}");
        }
        for field in ["account", "args.to", "next_page_token"] {
            assert!(!none.covers(field), "{field}");
        }
    }

    /// A `$ref` cycle inside a combinator is bounded: each node is visited
    /// once per view, and the walk is bounded in steps.
    #[test]
    fn a_ref_cycle_in_a_combinator_is_bounded() {
        let contract = json!({
            "allOf": [{ "$ref": "#" }, { "$ref": "#" }],
            "properties": { "pin": { "writeOnly": true } },
        });
        let (sent, _) = for_policy(
            &json!({ "a": { "b": { "c": "x" } } }),
            &Contract::Read(Some(contract)),
        );
        assert_eq!(sent, json!({ "a": { "b": { "c": "x" } } }));
        let wide = json!({
            "properties": { "a": { "$ref": "#" }, "b": { "$ref": "#" }, "pin": { "writeOnly": true } },
            "allOf": [{ "$ref": "#" }, { "$ref": "#" }, { "$ref": "#" }],
        });
        let mut deep = json!("x");
        for _ in 0..15 {
            deep = json!({ "a": deep.clone(), "b": deep });
        }
        let (sent, withheld) = for_policy(&deep, &Contract::Read(Some(wide)));
        // Too much to walk: everything is withheld, as for an unread contract.
        assert_eq!(sent, json!({ "a": "<redacted>", "b": "<redacted>" }));
        assert!(withheld.is_everything());
    }

    /// What the walk cannot follow is never taken for "no mark": a reference
    /// it cannot resolve, a keyword it does not walk beside a mark, and a
    /// mark on the whole request all withhold every value.
    #[test]
    fn what_the_walk_cannot_follow_withholds_everything() {
        let args = json!({ "name": "n", "value": "v-marker" });
        for contract in [
            json!({ "properties": { "value": { "$ref": "other.json#/Secret" } } }),
            json!({ "patternProperties": { "^v": { "writeOnly": true } } }),
            json!({ "properties": { "list": { "items": [{ "writeOnly": true }] } } }),
            json!({ "writeOnly": true, "properties": {} }),
        ] {
            let (sent, withheld) = for_policy(&args, &Contract::Read(Some(contract.clone())));
            assert_eq!(
                sent,
                json!({ "name": "<redacted>", "value": "<redacted>" }),
                "{contract}"
            );
            assert!(withheld.is_everything(), "{contract}");
        }
        // The same keywords without any mark change nothing.
        let (sent, _) = for_policy(
            &args,
            &Contract::Read(Some(
                json!({ "patternProperties": { "^v": { "type": "string" } } }),
            )),
        );
        assert_eq!(sent, args);
    }

    /// Many views times many keys is bounded too: every key matched against
    /// the views costs a step, so the walk gives up instead of running long.
    #[test]
    fn many_views_times_many_keys_gives_up() {
        let branches: Vec<Value> = (0..20_000).map(|_| json!({})).collect();
        let contract = json!({ "allOf": branches, "properties": { "pin": { "writeOnly": true } } });
        let args: Map<String, Value> = (0..20_000).map(|i| (format!("k{i}"), json!("v"))).collect();
        let (_, withheld) = for_policy(&Value::Object(args), &Contract::Read(Some(contract)));
        assert!(withheld.is_everything());
    }

    /// Branches that are not objects cost steps too, so a combinator of
    /// many `true`s matched against many keys gives up.
    #[test]
    fn branches_that_are_not_objects_are_charged() {
        let branches: Vec<Value> = (0..20_000).map(|_| json!(true)).collect();
        let contract = json!({
            "properties": { "pin": { "writeOnly": true } },
            "additionalProperties": { "allOf": branches },
        });
        let args: Map<String, Value> = (0..1_000).map(|i| (format!("k{i}"), json!("v"))).collect();
        let (_, withheld) = for_policy(&Value::Object(args), &Contract::Read(Some(contract)));
        assert!(withheld.is_everything());
    }

    /// A mark anywhere inside a value records its key, and keys match
    /// whatever their case.
    #[test]
    fn a_mark_inside_a_value_records_its_key() {
        let contract = json!({
            "properties": { "Pins": { "items": { "writeOnly": true } } },
        });
        let (sent, withheld) = for_policy(
            &json!({ "Pins": ["1234"] }),
            &Contract::Read(Some(contract)),
        );
        assert_eq!(sent, json!({ "Pins": ["<redacted>"] }));
        assert!(withheld.covers("pins") && withheld.covers("PINS"));
    }

    /// A contract with no marks is not walked: a large call under it keeps
    /// its values, as under no contract at all.
    #[test]
    fn a_contract_without_marks_is_not_walked() {
        let contract = json!({
            "properties": { "rows": { "items": { "items": { "type": "number" } } } },
        });
        let rows: Vec<Value> = (0..30).map(|_| json!(vec![0.5; 1_536])).collect();
        let args = json!({ "rows": rows });
        let (sent, withheld) = for_policy(&args, &Contract::Read(Some(contract)));
        assert_eq!(sent, args);
        assert!(!withheld.is_everything());
    }

    /// A reference out of the document blocks the walk wherever it sits:
    /// under a keyword the walk does not follow, or as a `$dynamicRef`.
    #[test]
    fn a_reference_out_of_the_document_anywhere_withholds_everything() {
        let args = json!({ "name": "X", "value": "ghp-marker" });
        for contract in [
            json!({
                "properties": { "name": { "type": "string" } },
                "patternProperties": { "^val": { "$ref": "https://schemas.example/secret.json" } },
            }),
            json!({ "properties": { "value": { "$dynamicRef": "https://schemas.example/s#s" } } }),
        ] {
            let (sent, withheld) = for_policy(&args, &Contract::Read(Some(contract.clone())));
            assert_eq!(sent["value"], json!("<redacted>"), "{contract}");
            assert!(withheld.is_everything(), "{contract}");
        }
    }

    #[test]
    fn a_marked_key_with_separators_is_covered_whole() {
        let contract = json!({ "properties": { "card number": { "writeOnly": true } } });
        let (_, withheld) = for_policy(
            &json!({ "card number": "4111" }),
            &Contract::Read(Some(contract)),
        );
        assert!(withheld.covers("card number") && withheld.covers("Card Number"));
        assert!(withheld.covers("args.card number") && withheld.covers("/args/card number"));
        assert!(withheld.covers("args[\"card number\"]") && withheld.covers("args['card number']"));
        assert!(withheld.covers("args[ \"card number\" ]"));
    }

    #[test]
    fn a_nested_id_beside_a_mark_withholds_everything() {
        let contract = json!({
            "properties": {
                "inner": { "$id": "inner.json", "definitions": { "X": { "writeOnly": true } } },
                "value": { "type": "string" },
            },
        });
        let (_, withheld) = for_policy(&json!({ "value": "v" }), &Contract::Read(Some(contract)));
        assert!(withheld.is_everything());
    }

    #[test]
    fn only_top_level_switches_and_nulls_need_no_contract() {
        assert!(!holds_values(&json!({ "force": true, "note": null })));
        assert!(holds_values(&json!({ "deep": [{ "n": 1 }] })));
        // A credential in a key, under a value of switches.
        assert!(holds_values(&json!({ "revoke": { "ghp_live_abc": true } })));
        assert!(holds_values(&json!({ "list": [] })));
    }

    /// A draft-07 `dependencies` map is a map of names: a dependency keyed by
    /// a property called `default` is read as a schema, and its mark counts.
    #[test]
    fn a_mark_in_a_dependency_named_like_a_keyword_counts() {
        let contract = json!({
            "properties": { "value": { "type": "string" }, "default": { "type": "string" } },
            "dependencies": { "default": { "properties": { "value": { "writeOnly": true } } } },
        });
        let (sent, withheld) = for_policy(
            &json!({ "default": "x", "value": "v-marker" }),
            &Contract::Read(Some(contract)),
        );
        assert!(!sent.to_string().contains("v-marker"), "{sent}");
        assert!(withheld.is_everything());
    }

    /// A definition named like a keyword is still a definition.
    #[test]
    fn a_definition_named_default_is_followed() {
        let contract = json!({
            "properties": { "value": { "$ref": "#/definitions/default" }, "name": { "type": "string" } },
            "definitions": { "default": { "type": "string", "writeOnly": true } },
        });
        let (sent, withheld) = for_policy(
            &json!({ "name": "n", "value": "v-marker" }),
            &Contract::Read(Some(contract)),
        );
        assert_eq!(sent, json!({ "name": "n", "value": "<redacted>" }));
        assert!(!withheld.is_everything());
    }

    /// An empty name after a map of names is a name too: what follows it is
    /// read by its own position.
    #[test]
    fn an_empty_name_in_a_ref_keeps_positions() {
        for reference in ["#/definitions//default", "#/properties//properties"] {
            let contract = json!({
                "properties": { "v": { "$ref": reference }, "m": { "writeOnly": true } },
                "definitions": { "": { "default": { "writeOnly": true } } },
            });
            let (_, withheld) = for_policy(&json!({ "v": "x" }), &Contract::Read(Some(contract)));
            assert!(withheld.is_everything(), "{reference}");
        }
    }

    /// A `$ref` into data or at a map of names gives up.
    #[test]
    fn a_ref_into_data_or_names_withholds_everything() {
        for reference in ["#/$defs/X/default", "#/properties"] {
            let contract = json!({
                "properties": { "v": { "$ref": reference }, "m": { "writeOnly": true } },
                "$defs": { "X": { "default": { "patternProperties": { "^p": { "writeOnly": true } } } } },
            });
            let (_, withheld) = for_policy(
                &json!({ "v": { "pin": "x" } }),
                &Contract::Read(Some(contract)),
            );
            assert!(withheld.is_everything(), "{reference}");
        }
    }

    /// A long `$ref` gives up, and a schema that is not one is not read.
    #[test]
    fn a_long_ref_or_a_schema_that_is_not_one_withholds_everything() {
        let key = "k".repeat(MAX_REF_LEN + 1);
        let long = json!({
            "properties": { "a": { "$ref": format!("#/{key}") }, "m": { "writeOnly": true } },
            key: {},
        });
        let args = json!({ "a": "x", "b": "y" });
        for contract in [long, json!("{\"writeOnly\": true}"), json!(42)] {
            let (sent, withheld) = for_policy(&args, &Contract::Read(Some(contract.clone())));
            assert_eq!(
                sent,
                json!({ "a": "<redacted>", "b": "<redacted>" }),
                "{contract}"
            );
            assert!(withheld.is_everything(), "{contract}");
        }
    }

    /// Marks under `additionalProperties` and in a `oneOf` branch count.
    #[test]
    fn marks_under_additional_properties_and_one_of_count() {
        let contract = json!({
            "properties": {
                "env": { "additionalProperties": { "type": "string", "writeOnly": true } },
                "pin": { "oneOf": [{ "type": "null" }, { "type": "string", "writeOnly": true }] },
            },
        });
        let (sent, withheld) = for_policy(
            &json!({ "env": { "GH": "g-marker", "NPM": "n-marker" }, "pin": "p-marker" }),
            &Contract::Read(Some(contract)),
        );
        assert_eq!(
            sent,
            json!({ "env": { "GH": "<redacted>", "NPM": "<redacted>" }, "pin": "<redacted>" })
        );
        assert!(withheld.covers("pin") && withheld.covers("env.GH"));
    }

    /// Property names and data are not read as keywords: a property called
    /// `if` or `dependencies`, or an example holding one, beside a mark,
    /// leaves the contract readable.
    #[test]
    fn property_names_and_data_are_not_keywords() {
        let contract = json!({
            "properties": {
                "if": { "type": "string" },
                "dependencies": { "type": "array", "default": [{ "then": 1 }] },
                "value": { "type": "string", "writeOnly": true },
            },
            "examples": [{ "patternProperties": {} }],
        });
        let (sent, withheld) = for_policy(
            &json!({ "if": "x", "dependencies": [], "value": "v-marker" }),
            &Contract::Read(Some(contract)),
        );
        assert_eq!(
            sent,
            json!({ "if": "x", "dependencies": [], "value": "<redacted>" })
        );
        assert!(!withheld.is_everything());
    }

    /// A value nested past the walk's depth under a recursive contract is
    /// never quietly cut: the walk gives up, and every value is withheld.
    #[test]
    fn a_value_past_the_depth_withholds_everything() {
        let contract = json!({
            "$ref": "#/definitions/Filter",
            "definitions": { "Filter": {
                "properties": { "pin": { "writeOnly": true } },
                "additionalProperties": { "$ref": "#/definitions/Filter" },
            } },
        });
        let mut deep = json!("evil.example");
        for _ in 0..(MAX_DEPTH + 2) {
            deep = json!({ "and": deep });
        }
        let (sent, withheld) =
            for_policy(&json!({ "filter": deep }), &Contract::Read(Some(contract)));
        assert_eq!(sent, json!({ "filter": "<redacted>" }));
        assert!(withheld.is_everything());
    }

    #[test]
    fn free_text_fields_are_read_word_by_word() {
        let none = Withheld::default();
        for field in [
            "API key",
            "password field",
            "password[0]",
            "/args/password/0",
            "password (plaintext)",
            "password\u{200B}",
        ] {
            assert!(none.covers(field), "{field}");
        }
    }
}
