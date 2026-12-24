//! A YAML file that may be anybody's, read in a time and to a size that have a limit, however it is written.

use std::cell::Cell;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// What a file may come to once the parts it repeats are written out.
const WRITTEN: usize = 4 << 20;
/// How deep a file goes, at most, and for how long it is read.
const DEEP: usize = 100;
const READING: std::time::Duration = std::time::Duration::from_secs(2);

/// Its parts stand one in the other more than `DEEP` times. The reader takes a time that grows with
/// the square of that, so it is asked first. Brackets in a text count too: no file has as many.
fn deep(bytes: &[u8]) -> bool {
    let mut brackets = 0usize;
    let mut above: Vec<usize> = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        let blank = line.iter().take_while(|b| **b == b' ').count();
        let rest = &line[blank..];
        if rest.is_empty() || rest[0] == b'#' {
            continue;
        }
        while above.last().is_some_and(|a| *a >= blank) {
            above.pop();
        }
        above.push(blank);
        // `- - - x` is a list in a list in a list; so is `? ? x` a name of names.
        let marks = rest
            .chunks(2)
            .take_while(|m| matches!(m, [b'-' | b'?' | b':', b' ' | b'\t']))
            .count();
        for b in rest {
            match b {
                b'[' | b'{' => brackets += 1,
                b']' | b'}' => brackets = brackets.saturating_sub(1),
                _ => {}
            }
            if brackets > DEEP {
                return true;
            }
        }
        if above.len() + marks + brackets > DEEP {
            return true;
        }
    }
    false
}

/// A YAML file of a repository as a value. A part that it names again and again (`*anchor`) is written out each
/// time, so a small file may stand for a huge one: what is written out has a limit of its own.
pub fn read(bytes: &[u8]) -> Result<Value, &'static str> {
    if deep(bytes) {
        return Err("has too many parts one inside the other to be read.");
    }
    let left = Cell::new(WRITTEN);
    let part = Part {
        left: &left,
        above: 0,
        until: std::time::Instant::now() + READING,
    };
    part.deserialize(serde_yaml_ng::Deserializer::from_slice(bytes))
        .map_err(|e| {
            // The reader has a limit of its own, on how often parts are named.
            if left.get() == 0 || e.to_string().contains("repetition limit") {
                "is too large to be read."
            } else {
                "is not a file this worker can read."
            }
        })
}

/// A value of the file, while there is something `left` of the limit. `above`: how long the names it
/// stands under are, which are written again for each of its settings.
#[derive(Clone, Copy)]
struct Part<'a> {
    left: &'a Cell<usize>,
    above: usize,
    until: std::time::Instant,
}

impl Part<'_> {
    fn take<E: Error>(&self, bytes: usize) -> Result<(), E> {
        match self.left.get().checked_sub(bytes + self.above + 16) {
            Some(left) if left > 0 && std::time::Instant::now() < self.until => {
                self.left.set(left);
                Ok(())
            }
            _ => {
                self.left.set(0);
                Err(E::custom("too large"))
            }
        }
    }
}

impl<'de> DeserializeSeed<'de> for Part<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Value, D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Part<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a setting")
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
        self.take(v.len()).map(|()| v.into())
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        self.take(0).map(|()| Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        self.take(0)?;
        let mut out = Vec::new();
        while let Some(item) = items.next_element_seed(self)? {
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Value, A::Error> {
        self.take(0)?;
        let mut out = serde_json::Map::new();
        while let Some(key) = fields.next_key::<String>()? {
            self.take(key.len())?;
            let inner = Part {
                above: self.above + key.len() + 1,
                ..self
            };
            out.insert(key, fields.next_value_seed(inner)?);
        }
        Ok(Value::Object(out))
    }
}
