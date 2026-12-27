//! A YAML file that may be anybody's, read in a time and to a size that have a limit, however it is written.

use std::cell::Cell;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// What a file may come to once the parts it repeats are written out.
const WRITTEN: usize = 4 << 20;
/// For how long a file is read.
const READING: std::time::Duration = std::time::Duration::from_secs(2);
/// The lists a file may open times its bytes: at each word the reader goes through all that are open.
const OPEN: usize = 1_000_000_000;

/// The brackets that may open a list, closed or not: only a reader of all of it knows which are. Inside a word or right
/// after a quote (`\033[32m`, `"[INFO]"`) none is opened.
fn lists(bytes: &[u8]) -> usize {
    let mut before = b' ';
    let opens = bytes.iter().filter(|b| {
        let at = std::mem::replace(&mut before, **b);
        let begins = at.is_ascii_whitespace() || !at.is_ascii() || b"[{,:?".contains(&at);
        begins && matches!(b, b'[' | b'{')
    });
    opens.count()
}

/// A YAML file of a repository as a value. A part that it names again and again (`*anchor`) is written out each
/// time, so a small file may stand for a huge one: what is written out has a limit of its own.
pub fn read(bytes: &[u8]) -> Result<Value, &'static str> {
    // Nothing yet, or only comments.
    let says = |line: &[u8]| {
        let line = line.trim_ascii();
        !line.is_empty() && !line.starts_with(b"#") && line != b"---"
    };
    if !bytes.split(|b| *b == b'\n').any(says) {
        return Ok(Value::Null);
    }
    if lists(bytes).saturating_mul(bytes.len()) > OPEN {
        return Err("has too many lists to be read.");
    }
    let left = Cell::new(WRITTEN);
    let part = Part {
        left: &left,
        above: 0,
        until: std::time::Instant::now() + READING,
    };
    part.deserialize(serde_yaml_ng::Deserializer::from_slice(bytes))
        .map_err(|e| {
            // The reader has limits of its own: how often parts are named, and how deep they go.
            let e = e.to_string();
            if left.get() == 0 || e.contains("repetition limit") {
                "is too large to be read."
            } else if e.contains("recursion limit") {
                "has too many parts one inside the other to be read."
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounded::{alone, worked};

    /// However it is written, a file is read or refused in a moment.
    #[test]
    fn a_file_made_to_take_long_is_refused_at_once() {
        let (inside, lists, broken) = ("one inside the other", "too many lists", "can read");
        let steps = |n: usize, of: &dyn Fn(usize) -> String| (0..n).map(of).collect::<String>();
        let deep = |n: usize| format!("a: {}{}", "[".repeat(n), "]".repeat(n));
        let _alone = alone();
        let started = worked();
        for (what, text, why) in [
            ("one too many", deep(130), inside),
            ("many too many", deep(5_000), inside),
            ("lists", deep(200_000), lists),
            (
                "names",
                format!("a: {}", "{a: b, c: ".repeat(90_000)),
                lists,
            ),
            ("names of lists", "[?".repeat(90_000), lists),
            // What looks as if it closed them is in a text.
            ("closed in a text", "[\"]\",".repeat(90_000), lists),
            ("and on more lines", "[\"x\n]\",".repeat(90_000), lists),
            ("other ends of a line", "[\r".repeat(90_000), lists),
            ("and others", "[\u{85}".repeat(90_000), lists),
            // Few are open, and each of the words after them goes through all.
            (
                "many words",
                format!(
                    "a: {}\nb: |\n{}",
                    "[".repeat(9_000),
                    "  x y z\n".repeat(20_000)
                ),
                lists,
            ),
            ("one line", format!("a:\n{}x", "- ".repeat(200_000)), inside),
            (
                "names of names",
                format!("{}x", "? ".repeat(200_000)),
                broken,
            ),
            ("tabs", format!("a:\n{}x", "-\t".repeat(200_000)), broken),
            (
                "lines",
                steps(700, &|n| format!("{}k:\n", " ".repeat(n))),
                inside,
            ),
            (
                "lines of lists",
                steps(700, &|n| format!("{}-\n", " ".repeat(n))),
                inside,
            ),
        ] {
            let told = read(text.as_bytes()).unwrap_err();
            assert!(told.contains(why), "{what}: {told}");
        }
        assert!(worked() - started < 20.0, "{}", worked() - started);
        assert!(read(deep(100).as_bytes()).is_ok());
    }

    /// Brackets in a text open nothing: a script that prints colours is an ordinary one.
    #[test]
    fn a_file_with_many_brackets_in_its_texts_is_read() {
        // It is read for two seconds.
        let _alone = alone();
        let script = concat!(
            "      echo -e \"\\033[32mstep\\033[0m\"\n",
            "      echo \"[INFO] packed\" '{' \"[1/3\"\n",
            "      if [[ -f x ]]; then echo ${A[0]}; fi\n",
        );
        let text = format!("a:\n  start: |\n{}", script.repeat(400));
        let told = read(text.as_bytes()).unwrap();
        assert_eq!(told["a"]["start"].as_str().unwrap().lines().count(), 1_200);
        // As many as a file of lists could not have.
        let line = "    - echo -e \"\\033[32mstep\\033[0m\" \"[INFO]\" \"[1/3\" ${A[0]}\n";
        let text = format!("a:\n{}", line.repeat(9_000));
        let brackets = text.matches(['[', '{']).count();
        assert!(brackets * text.len() > 10 * OPEN);
        assert!(read(text.as_bytes()).is_ok());
        // What a large project writes: many lines, few of its lists open at once.
        let settings: String = (0..60)
            .map(|n| format!("      SETTING_{n}: \"{n}\"\n"))
            .collect();
        let one = |n: usize| {
            format!("  w{n}:\n    ports: [80, {{a: [1]}}]\n    environment:\n{settings}")
        };
        let text = format!("containers:\n{}", (0..300).map(one).collect::<String>());
        assert!(read(text.as_bytes()).is_ok());
    }

    #[test]
    fn nothing_yet_is_an_empty_file() {
        for text in ["", "\n\n", "# nothing yet\n", "---\n# later\n"] {
            assert_eq!(read(text.as_bytes()), Ok(Value::Null), "{text:?}");
        }
    }
}
