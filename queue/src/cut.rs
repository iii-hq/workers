//! The start of what a message holds, for a screen: one message may hold ten
//! thousand rows, and nobody reads them on a phone, nor can a phone take them.
//!
//! What is short stays whole, so the fields that name a message are there
//! whatever is next to them; a long list, text or group of fields is cut to
//! its start, and a [`Cut`] says how much of it there was.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::functions::Step;

/// The most values (each number, text, list, group of fields…) and about the
/// most bytes of one message in a short answer. This is the one place that
/// says so: what shows a message asks for it short, and shows what it gets.
pub const MOST: Room = Room {
    values: 2_000,
    bytes: 64 * 1024,
};
/// The most items of a list, or fields of a group, once it is cut.
const MOST_ITEMS: usize = 200;

/// Something of a payload that is there only from its start.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct Cut {
    /// Where, from the payload: a field's name, or a place in a list from 0.
    /// Empty: the payload itself.
    pub path: Vec<Step>,
    /// So many are in the answer, the first ones: a list's items, an object's
    /// fields, or a text's characters.
    pub kept: u64,
    /// So many there are.
    pub of: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub values: usize,
    pub bytes: usize,
}

impl Room {
    fn holds(self, other: Room) -> bool {
        other.values <= self.values && other.bytes <= self.bytes
    }

    fn less(self, other: Room) -> Room {
        Room {
            values: self.values.saturating_sub(other.values),
            bytes: self.bytes.saturating_sub(other.bytes),
        }
    }

    fn part(self, of: usize) -> Room {
        Room {
            values: self.values / of,
            bytes: self.bytes / of,
        }
    }
}

/// How large a value is, itself counted: about its bytes as JSON.
pub fn size(value: &Value) -> Room {
    let mut all = Room {
        values: 1,
        bytes: 2,
    };
    let mut add = |more: Room| {
        all.values += more.values;
        all.bytes += more.bytes + 1;
    };
    match value {
        Value::Null | Value::Bool(_) => all.bytes = 4,
        Value::Number(number) => all.bytes = number.to_string().len(),
        Value::String(text) => all.bytes += text.len(),
        Value::Array(items) => items.iter().for_each(|item| add(size(item))),
        Value::Object(fields) => {
            for (name, value) in fields {
                add(with_name(name, size(value)));
            }
        }
    }
    all
}

fn with_name(name: &str, size: Room) -> Room {
    Room {
        bytes: size.bytes + name.len() + 3,
        ..size
    }
}

/// Cuts what is too long in `payload`; empty when all of it stays.
pub fn shorten(payload: &mut Value) -> Vec<Cut> {
    let mut cuts = Vec::new();
    cut(payload, MOST, &mut Vec::new(), &mut cuts);
    cuts
}

fn cut(value: &mut Value, room: Room, path: &mut Vec<Step>, cuts: &mut Vec<Cut>) {
    if room.holds(size(value)) {
        return;
    }
    let (kept, of) = match value {
        Value::String(text) => cut_text(text, room.bytes),
        Value::Array(items) => cut_list(items, room, path, cuts),
        Value::Object(fields) => cut_fields(fields, room, path, cuts),
        Value::Null | Value::Bool(_) | Value::Number(_) => return,
    };
    if kept < of {
        cuts.push(Cut {
            path: path.clone(),
            kept: kept as u64,
            of: of as u64,
        });
    }
}

fn cut_text(text: &mut String, bytes: usize) -> (usize, usize) {
    let of = text.chars().count();
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text.chars().count(), of)
}

/// The first items that fit whole; when not even the first does, its start.
fn cut_list(
    items: &mut Vec<Value>,
    room: Room,
    path: &mut Vec<Step>,
    cuts: &mut Vec<Cut>,
) -> (usize, usize) {
    let of = items.len();
    let kept = fitting(items.iter().map(size), room);
    items.truncate(kept.max(1));
    if kept == 0
        && let Some(first) = items.first_mut()
    {
        path.push(Step::Item(0));
        cut(first, room, path, cuts);
        path.pop();
    }
    (items.len(), of)
}

/// Every field, the long ones cut to a fair share of what the others leave;
/// the first ones only, as of a list, when there are too many.
fn cut_fields(
    fields: &mut Map<String, Value>,
    room: Room,
    path: &mut Vec<Step>,
    cuts: &mut Vec<Cut>,
) -> (usize, usize) {
    let of = fields.len();
    let sizes: Vec<(String, Room)> = fields
        .iter()
        .map(|(name, value)| (name.clone(), with_name(name, size(value))))
        .collect();
    // Of each, the least it can be cut to.
    let least: usize = sizes.iter().map(|(name, _)| name.len() + 32).sum();
    let mut long = sizes;
    if of > MOST_ITEMS.min(room.values) || least > room.bytes {
        let kept = fitting(long.iter().map(|(_, size)| *size), room).max(1);
        for (name, _) in long.drain(kept..) {
            fields.remove(&name);
        }
        if kept > 1 {
            return (kept, of);
        }
    }
    let share_of = |size: &Room| {
        (size.values as f64 / MOST.values as f64).max(size.bytes as f64 / MOST.bytes as f64)
    };
    long.sort_by(|(_, a), (_, b)| share_of(a).total_cmp(&share_of(b)));
    let (mut left, mut others) = (room, long.len());
    for (name, whole) in long {
        let share = left.part(others);
        others -= 1;
        let mut takes = whole;
        if !share.holds(whole)
            && let Some(value) = fields.get_mut(&name)
        {
            path.push(Step::Field(name.clone()));
            cut(value, share, path, cuts);
            path.pop();
            takes = with_name(&name, size(value));
        }
        left = left.less(takes);
    }
    (fields.len(), of)
}

/// How many of these fit one after the other, at most [`MOST_ITEMS`].
fn fitting(sizes: impl Iterator<Item = Room>, room: Room) -> usize {
    let mut left = room;
    sizes
        .take(MOST_ITEMS)
        .take_while(|size| {
            let fits = left.holds(*size);
            left = left.less(*size);
            fits
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(n: usize) -> Value {
        (0..n)
            .map(|i| json!({"sku": format!("SKU-{i:06}"), "warehouse": "lisbon", "quantity": i}))
            .collect()
    }

    fn at(path: &[Value], kept: u64, of: u64) -> Value {
        json!({"path": path, "kept": kept, "of": of})
    }

    fn shortened(payload: &Value) -> (Value, Value) {
        let mut short = payload.clone();
        let cuts = shorten(&mut short);
        (short, serde_json::to_value(cuts).unwrap())
    }

    /// A little over the limits is fine: the names, and one of each.
    fn assert_short(value: &Value) {
        let room = Room {
            values: MOST.values + MOST.values / 4,
            bytes: MOST.bytes + MOST.bytes / 4,
        };
        assert!(room.holds(size(value)), "{:?}", size(value));
    }

    #[test]
    fn what_is_short_stays_as_it_is() {
        for payload in [
            json!(null),
            json!(9_007_199_254_740_993_i64),
            json!({"to": "mira@acme.example", "html": "x".repeat(40_000)}),
            json!({"rows": rows(300)}),
        ] {
            assert_eq!(shortened(&payload), (payload.clone(), json!([])));
        }
    }

    #[test]
    fn the_first_rows_of_a_long_list_and_all_that_is_next_to_it() {
        let payload =
            json!({"warehouse": "lisbon", "rows": rows(10_000), "to": "mira@acme.example"});
        let (short, cuts) = shortened(&payload);
        assert_eq!(cuts, json!([at(&[json!("rows")], 200, 10_000)]));
        assert_eq!(short["warehouse"], "lisbon");
        assert_eq!(short["to"], "mira@acme.example");
        assert_eq!(short["rows"], rows(200));
    }

    #[test]
    fn inside_an_envelope_the_envelope_stays() {
        let payload = json!({"function_id": "stock::sync", "data": {"to": "lisbon", "rows": rows(3_000)},
            "message_id": "m", "max_retries": 3, "backoff_ms": 1000, "traceparent": "00-ab-cd-01"});
        let (short, cuts) = shortened(&payload);
        assert_eq!(
            cuts,
            json!([at(&[json!("data"), json!("rows")], 200, 3_000)])
        );
        for name in ["function_id", "message_id", "backoff_ms", "traceparent"] {
            assert_eq!(short[name], payload[name]);
        }
        assert_eq!(short["data"]["to"], "lisbon");
    }

    #[test]
    fn a_list_or_a_text_by_itself() {
        let (short, cuts) = shortened(&rows(5_000));
        assert_eq!(cuts, json!([at(&[], 200, 5_000)]));
        assert_eq!(short, rows(200));
        let text = "ação ".repeat(40_000);
        let (short, cuts) = shortened(&json!(text));
        let kept = short.as_str().unwrap().chars().count() as u64;
        assert_eq!(cuts, json!([at(&[], kept, 200_000)]));
        assert!(kept > 40_000 && text.starts_with(short.as_str().unwrap()));
    }

    #[test]
    fn the_start_of_the_first_item_when_that_alone_is_too_long() {
        let payload = json!({"batches": [{"id": 7, "rows": rows(4_000)}, {"id": 8, "rows": []}]});
        let (short, cuts) = shortened(&payload);
        assert_eq!(
            cuts,
            json!([
                at(&[json!("batches"), json!(0), json!("rows")], 200, 4_000),
                at(&[json!("batches")], 1, 2)
            ])
        );
        assert_eq!(short["batches"][0]["id"], 7);
    }

    #[test]
    fn two_long_ones_share_the_room() {
        let payload = json!({"html": "x".repeat(500_000), "text": "y".repeat(500_000), "note": "z".repeat(9_000)});
        let (short, cuts) = shortened(&payload);
        assert_eq!(short["note"], payload["note"]);
        assert_eq!(cuts.as_array().unwrap().len(), 2);
        for name in ["html", "text"] {
            assert!(short[name].as_str().unwrap().len() > 20_000);
        }
        assert_short(&short);
    }

    #[test]
    fn never_much_more_than_the_room_whatever_the_shape() {
        let wide = |n: usize, value: Value| -> Value {
            (0..n)
                .map(|i| (format!("f{i:05}"), value.clone()))
                .collect::<Map<_, _>>()
                .into()
        };
        let mut deep = json!("x".repeat(200_000));
        for _ in 0..40 {
            deep = json!({"in": deep, "beside": [1, 2, 3]});
        }
        for payload in [
            json!(
                (0..80_000)
                    .map(|i| json!({"s": i, "q": 1}))
                    .collect::<Vec<_>>()
            ),
            json!({"rows": (0..40_000).collect::<Vec<_>>()}),
            wide(40_000, json!(1)),
            wide(200, wide(200, json!(1))),
            wide(150, json!("w".repeat(5_000))),
            wide(100, rows(500)),
            json!({"n".repeat(300_000): 1, "to": "lisbon"}),
            deep,
        ] {
            let (short, cuts) = shortened(&payload);
            assert_ne!(cuts, json!([]));
            // One name of 300 KB is as long as it is.
            if payload.get("to").is_none() {
                assert_short(&short);
            }
        }
        let (short, cuts) = shortened(&wide(40_000, json!(1)));
        assert_eq!(cuts, json!([at(&[], 200, 40_000)]));
        assert_eq!(short["f00199"], 1);
    }
}
