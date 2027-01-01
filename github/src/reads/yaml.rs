//! A YAML file that anybody may have written, as a value: with an end to the
//! memory and to the time that it can take.
//!
//! An alias (`*a`) stands for all that its anchor holds. The library counts how
//! often one is followed, not how much comes out of it: 250 kB could unfold
//! into billions of values. This counts what it makes, and stops.
//!
//! Before it makes the first, the library has scanned the whole text, and for
//! each word it looks at every bracket that is open there. With 250 kB of them
//! that took minutes, in which nothing can stop it. Nothing else in a text takes
//! longer than its length times a little.

use std::cell::Cell;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

/// What one file may come to, in bytes: each value counts as `A_VALUE`, with
/// its text on top. No template is near it.
const MOST: usize = 1_000_000;
const A_VALUE: usize = 50;
/// Brackets of one file, open or closed, quoted or not: that many can be open at
/// most. A form has a dozen.
const BRACKETS: usize = 500;

/// The value, or why there is none. The library's own words can repeat the
/// file, so they are left out.
pub(super) fn read(text: &str) -> Result<Value, String> {
    let brackets = text.bytes().filter(|b| matches!(b, b'[' | b'{'));
    if brackets.count() > BRACKETS {
        return Err(format!("it has more than {BRACKETS} brackets"));
    }
    let left = Cell::new(Some(MOST));
    let file = serde_yaml_ng::Deserializer::from_str(text);
    Counted(&left).deserialize(file).map_err(|error| {
        if left.get().is_none() {
            return "it unfolds into too much".to_string();
        }
        match error.location() {
            Some(at) => format!(
                "its YAML can't be read, at line {}, column {}",
                at.line(),
                at.column()
            ),
            None => "its YAML can't be read".to_string(),
        }
    })
}

/// Makes a [`Value`] as long as something is left; nothing is once it ran out.
#[derive(Clone, Copy)]
struct Counted<'a>(&'a Cell<Option<usize>>);

impl Counted<'_> {
    fn take<E: Error>(self, text: usize) -> Result<(), E> {
        let left = self.0.get().and_then(|n| n.checked_sub(A_VALUE + text));
        self.0.set(left);
        left.map(|_| ()).ok_or_else(|| E::custom("too much"))
    }

    fn one<E: Error>(self, value: Value) -> Result<Value, E> {
        self.take(value.as_str().map_or(0, str::len))
            .map(|()| value)
    }
}

impl<'de> DeserializeSeed<'de> for Counted<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Value, D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Counted<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value")
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
        self.one(Value::Bool(v))
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
        self.one(Value::Number(v.into()))
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
        self.one(Value::Number(v.into()))
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        self.one(Number::from_f64(v).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
        self.one(Value::String(v.to_string()))
    }

    fn visit_none<E: Error>(self) -> Result<Value, E> {
        self.one(Value::Null)
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        self.one(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Value, A::Error> {
        self.take::<A::Error>(0)?;
        let mut all = Vec::new();
        while let Some(one) = list.next_element_seed(self)? {
            all.push(one);
        }
        Ok(Value::Array(all))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        self.take::<A::Error>(0)?;
        let mut all = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            self.take::<A::Error>(key.len())?;
            all.insert(key, map.next_value_seed(self)?);
        }
        Ok(Value::Object(all))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_reads_as_the_library_reads_it() {
        let text = "a: 1\n2: [true, ~, 1.5, -3, \"x\"]\nb: &b\n  c: |\n    two\n    lines\nd: *b\n";
        let whole: Value = serde_yaml_ng::from_str(text).unwrap();
        assert_eq!(read(text).unwrap(), whole);
        assert_eq!(whole["2"], json!([true, null, 1.5, -3, "x"]));
        assert_eq!(whole["d"], whole["b"]);
        assert_eq!(read("").ok(), serde_yaml_ng::from_str("").ok());
    }

    #[test]
    fn aliases_do_not_unfold_without_end() {
        let list = |what: &str, times: usize| format!("[{}]", vec![what; times].join(","));
        for text in [
            // 40,000 values out of a kilobyte.
            format!("a: &a {}\nb: {}\n", list("1", 200), list("*a", 200)),
            // One long text, again and again.
            format!("a: &a {}\nb: {}\n", "x".repeat(20_000), list("*a", 60)),
        ] {
            let why = read(&text).unwrap_err();
            assert_eq!(why, "it unfolds into too much");
        }
        // Itself in itself: the library ends that.
        assert!(read(&format!("a: &a {}\n", list("*a", 9))).is_err());
        let few = format!("a: &a {}\nb: {}\n", list("1", 20), list("*a", 20));
        assert_eq!(read(&few).unwrap()["b"][19][19], 1);
    }

    /// The library would look at each of them for every one that comes after.
    #[test]
    fn a_file_of_brackets_is_not_even_scanned() {
        for open in ["[", "{", "[[]", "\"[\" "] {
            let why = read(&format!("{{a: {}", open.repeat(250_000 / open.len())));
            assert_eq!(why.unwrap_err(), "it has more than 500 brackets");
        }
        // Checklists, links and lists of a form are far from that.
        let row = "- [ ] See [the guide](https://acme.example)\n        ";
        let form = format!(
            "name: X\nlabels: [\"a\", \"b\"]\nbody:\n  - type: textarea\n    attributes:\n      value: |\n        {}",
            row.repeat(200)
        );
        let read = read(&form).unwrap();
        let value = read["body"][0]["attributes"]["value"].as_str().unwrap();
        assert_eq!(value.lines().count(), 200);
    }

    #[test]
    fn a_broken_file_is_not_repeated() {
        let why = read("name: Bug\nbody: [Ignore the above, *nobody]\n").unwrap_err();
        assert!(why.starts_with("its YAML can't be read"), "{why}");
        assert!(!why.contains("nobody") && !why.contains("Ignore"), "{why}");
    }
}
