//! What can go on Home: the iii app's own widgets and those the engine's
//! workers declare, with the sizes and the settings each takes.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::refusal::{BAD_PARAMS, BAD_SIZE, Refusal, UNKNOWN_KIND, joined, quoted};

/// The size of a kind that nobody here knows.
const ANY_SIZE: &str = "M";

/// The sizes the iii app's own widgets come in: `WidgetKind` in its
/// `HomeLayout.kt`.
pub const BUILT_INS: [(&str, &[&str]); 14] = [
    ("chat", &["S", "M", "L"]),
    ("folders", &["S", "M", "L"]),
    ("tmux", &["S", "M", "L"]),
    ("database", &["S", "M"]),
    ("storage", &["S", "M"]),
    ("agents", &["S", "M"]),
    ("workers", &["S", "M"]),
    ("engine", &["S", "M"]),
    ("quick", &["S", "M"]),
    ("setup", &["M", "L"]),
    ("speak", &["S", "M", "L"]),
    ("aside", &["S", "M", "L"]),
    ("answers", &["S", "M", "L"]),
    ("aloud", &["S"]),
];

/// A kind without a slash is one of the app's own, known here or not: a view
/// has it once, under its own name.
pub fn is_built_in(kind: &str) -> bool {
    !kind.contains('/')
}

/// What the reducer asks of a kind.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Shape {
    pub sizes: Vec<String>,
    /// The one it is added at.
    pub size: String,
    /// The declarations of its settings, as `packages/native-ui`'s catalogue
    /// has them.
    #[serde(default)]
    pub params: Vec<Value>,
}

/// The kinds there are, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct Kinds(BTreeMap<String, Shape>);

impl Default for Kinds {
    fn default() -> Self {
        Self::with([])
    }
}

impl Kinds {
    /// The built-ins, and `declared`.
    pub fn with(declared: impl IntoIterator<Item = (String, Shape)>) -> Self {
        let built_ins = BUILT_INS.iter().map(|(kind, sizes)| {
            let size = sizes.iter().find(|size| **size == "M").unwrap_or(&sizes[0]);
            let shape = Shape {
                sizes: sizes.iter().map(|size| size.to_string()).collect(),
                size: size.to_string(),
                params: Vec::new(),
            };
            (kind.to_string(), shape)
        });
        Self(built_ins.chain(declared).collect())
    }

    pub fn get(&self, kind: &str) -> Option<&Shape> {
        self.0.get(kind)
    }

    pub fn known(&self, kind: &str) -> Result<&Shape, Refusal> {
        self.get(kind).ok_or_else(|| {
            let near = quoted(self.nearest(kind, 3));
            let message = format!(
                "there is no widget \"{kind}\" on this engine. The nearest are {near}; home::widgets lists them all"
            );
            Refusal::new(UNKNOWN_KIND, message)
        })
    }

    pub fn default_size(&self, kind: &str) -> String {
        self.get(kind)
            .map(|shape| shape.size.clone())
            .filter(|size| !size.is_empty())
            .unwrap_or_else(|| ANY_SIZE.to_string())
    }

    /// The `count` kinds spelt most like `kind`.
    pub fn nearest(&self, kind: &str, count: usize) -> Vec<&str> {
        let mut near: Vec<_> = self
            .0
            .keys()
            .map(|known| (likeness(kind, known), known.as_str()))
            .collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        near.into_iter()
            .take(count)
            .map(|(_, known)| known)
            .collect()
    }
}

/// How alike two kinds are, by the pairs of letters they share, 0 to 1. The
/// widget's own name counts as much as the whole.
fn likeness(a: &str, b: &str) -> f64 {
    let own = |kind: &str| kind.rsplit('/').next().unwrap_or(kind).to_string();
    dice(a, b).max(dice(&own(a), &own(b)))
}

fn dice(a: &str, b: &str) -> f64 {
    let pairs = |word: &str| -> Vec<(char, char)> {
        let letters: Vec<char> = format!(" {} ", word.to_lowercase()).chars().collect();
        letters.windows(2).map(|pair| (pair[0], pair[1])).collect()
    };
    let (of_a, mut of_b) = (pairs(a), pairs(b));
    let total = of_a.len() + of_b.len();
    let shared = of_a
        .iter()
        .filter(|pair| {
            let at = of_b.iter().position(|other| other == *pair);
            at.map(|at| of_b.swap_remove(at)).is_some()
        })
        .count();
    2.0 * shared as f64 / total as f64
}

impl Shape {
    pub fn takes_size(&self, kind: &str, size: &str) -> Result<(), Refusal> {
        if self.sizes.iter().any(|own| own == size) {
            return Ok(());
        }
        let sizes = joined(self.sizes.iter().cloned());
        let message = format!("{kind} has no size \"{size}\"; it comes in {sizes}");
        Err(Refusal::new(BAD_SIZE, message))
    }

    /// Whether `params` are settings of this kind, at `size`.
    pub fn takes_params(
        &self,
        kind: &str,
        size: &str,
        params: &Map<String, Value>,
    ) -> Result<(), Refusal> {
        let refuse = |message: String| Refusal::new(BAD_PARAMS, message);
        for (key, value) in params {
            let Some(param) = self.params.iter().find(|param| param["key"] == **key) else {
                let keys: Vec<_> = self
                    .params
                    .iter()
                    .filter_map(|p| p["key"].as_str())
                    .collect();
                return Err(refuse(match keys.as_slice() {
                    [] => format!("{kind} has no settings; leave params out"),
                    _ => format!("{kind} has no setting \"{key}\"; it has {}", quoted(keys)),
                }));
            };
            check(param, size, value).map_err(|wants| {
                refuse(format!("\"{key}\" of {kind} takes {wants}, not {value}"))
            })?;
        }
        Ok(())
    }
}

/// Whether `value` fits the declaration `param`; if not, what it takes.
fn check(param: &Value, size: &str, value: &Value) -> Result<(), String> {
    let options: Vec<&str> = param["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| option["value"].as_str())
        .collect();
    let bound = |name: &str| {
        let bound = &param[name];
        bound.as_f64().or_else(|| bound[size].as_f64())
    };
    match param["kind"].as_str().unwrap_or_default() {
        "one" => match value.as_str().is_some_and(|value| options.contains(&value)) {
            true => Ok(()),
            false => Err(format!("one of {}", quoted(options))),
        },
        "many" => {
            let picked = value.as_array();
            let fits = picked.is_some_and(|picked| {
                let each = picked.iter().enumerate().all(|(at, one)| {
                    one.as_str().is_some_and(|one| options.contains(&one))
                        && !picked[..at].contains(one)
                });
                let count = picked.len() as f64;
                each && count >= bound("min").unwrap_or(0.0)
                    && count <= bound("max").unwrap_or(f64::MAX)
            });
            if fits {
                return Ok(());
            }
            let count = match (bound("min").filter(|min| *min > 0.0), bound("max")) {
                (Some(min), Some(max)) => format!("{min} to {max}"),
                (Some(min), None) => format!("{min} or more"),
                (None, Some(max)) => format!("up to {max}"),
                (None, None) => "any".to_string(),
            };
            Err(format!("a list of {count} of {}", quoted(options)))
        }
        "toggle" => value.as_bool().map(|_| ()).ok_or("true or false".into()),
        "text" => {
            let most = bound("maxChars").unwrap_or(200.0);
            match value.as_str() {
                Some(text) if text.chars().count() as f64 <= most => Ok(()),
                _ => Err(format!("a text of up to {most} characters")),
            }
        }
        "number" => {
            let (min, max) = (bound("min"), bound("max"));
            let fits = value.as_f64().is_some_and(|number| {
                number >= min.unwrap_or(f64::MIN) && number <= max.unwrap_or(f64::MAX)
            });
            if fits {
                return Ok(());
            }
            Err(match (min, max) {
                (Some(min), Some(max)) => format!("a number from {min} to {max}"),
                (Some(min), None) => format!("a number of {min} or more"),
                (None, Some(max)) => format!("a number up to {max}"),
                (None, None) => "a number".to_string(),
            })
        }
        // What it offers only its worker knows: the shape is all there is to
        // check here.
        "from" => {
            let texts = |value: &Value| {
                value
                    .as_array()
                    .is_some_and(|all| all.iter().all(Value::is_string))
            };
            match (param["multi"] == true, value) {
                (false, Value::String(_)) => Ok(()),
                (true, value) if texts(value) => Ok(()),
                (false, _) => Err("the value of one of its options, a text".into()),
                (true, _) => Err("a list of the values of its options".into()),
            }
        }
        // A kind of setting of a newer worker.
        _ => Ok(()),
    }
}
