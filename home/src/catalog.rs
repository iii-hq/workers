//! The widgets that can go on this engine's Home: the iii app's own, and those
//! its workers declare in their `<ns>::native-ui` functions.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::kinds::{Kinds, Shape, middle};
use crate::model::View;
use crate::table::TABLE;
use crate::words::line;

const TIMEOUT: Duration = Duration::from_secs(10);
/// A form does not wait longer for the names one of its settings offers.
const OPTIONS_TIMEOUT: Duration = Duration::from_secs(3);
/// Names that one setting offers.
const MAX_OPTIONS: usize = 50;
/// Widgets that go with a view, and how many of them one worker has.
const MAX_FITS: usize = 8;
const MAX_FITS_OF_ONE: usize = 3;
/// Characters of a widget's title, of its blurb, and of its settings as a
/// sentence. The SDK of the native apps takes less.
const MAX_TITLE: usize = 64;
const MAX_BLURB: usize = 300;
const MAX_SAY: usize = 1_000;
/// The function that carries a worker's native app, and its widgets.
const NATIVE_UI: &str = "::native-ui";

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Widget {
    /// What `add` takes: `chat`, `system/machine`.
    pub kind: String,
    /// The worker whose functions feed it. Absent: the iii app itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    pub title: String,
    /// What it shows, in one line.
    pub blurb: String,
    pub icon: String,
    pub sizes: Vec<String>,
    /// The size it is added at when none is said.
    pub size: String,
    /// The questions it answers: `me` (does something wait for me?), `ok` (is
    /// it healthy?), `run` (what runs now?), `code`, `data`, `machine`.
    pub asks: Vec<String>,
    /// Other words to find it by.
    pub words: Vec<String>,
    /// Its settings as one sentence. `{key}` is a setting's value, `{key:}` the
    /// same in the middle of a sentence, `{key:with it|without it}` a toggle in
    /// words, and `[ … {key} … ]` a part that is there while its settings are.
    /// A setting without a value reads "a queue you choose", by its label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    /// Its settings, only when asked for by `kind`: what each takes, and for a
    /// `from` the `options` there are now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<Value>>,
}

/// What there is, as read last.
struct Shown {
    widgets: Vec<Widget>,
    kinds: Kinds,
}

pub struct Catalog {
    bus: Arc<dyn Bus>,
    shown: RwLock<Arc<Shown>>,
}

impl Catalog {
    /// The iii app's own widgets that need no worker, until [`Catalog::read`].
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        let shown = Arc::new(shown(&json!([])));
        Self {
            bus,
            shown: RwLock::new(shown),
        }
    }

    /// Reads what the engine's workers declare now.
    pub async fn read(&self) -> Result<(), Error> {
        let ask = json!({ "include_internal": true });
        let ask = Outgoing::new("engine::functions::list", ask, TIMEOUT);
        let answer = self.bus.call(ask).await?;
        // An answer that is no list says nothing about what there is.
        if answer["functions"].is_array() {
            let shown = Arc::new(shown(&answer["functions"]));
            *self.shown.write().unwrap_or_else(PoisonError::into_inner) = shown;
        }
        Ok(())
    }

    fn shown(&self) -> Arc<Shown> {
        let shown = self.shown.read().unwrap_or_else(PoisonError::into_inner);
        shown.clone()
    }

    pub fn kinds(&self) -> Kinds {
        self.shown().kinds.clone()
    }

    /// The kinds there are, with those of `wanted` that a worker brought since
    /// they were last read.
    pub async fn kinds_with<'a>(&self, wanted: impl IntoIterator<Item = &'a str>) -> Kinds {
        let kinds = self.kinds();
        if wanted.into_iter().all(|kind| kinds.get(kind).is_some()) {
            return kinds;
        }
        if let Err(error) = self.read().await {
            tracing::warn!(%error, "the widgets could not be read again");
        }
        self.kinds()
    }

    /// The title of a kind, also of one whose worker is not here.
    pub fn title(&self, kind: &str) -> Option<String> {
        let shown = self.shown();
        let there = shown.widgets.iter().find(|widget| widget.kind == kind);
        let own = || TABLE.built_in.iter().find(|widget| widget.kind == kind);
        there
            .map(|widget| widget.title.clone())
            .or_else(|| own().map(|widget| widget.title.clone()))
    }

    /// The worker that feeds a kind.
    pub fn worker(&self, kind: &str) -> Option<String> {
        match kind.split_once('/') {
            Some((ns, _)) => Some(ns.to_string()),
            None => {
                let own = TABLE.built_in.iter().find(|widget| widget.kind == kind);
                own.and_then(|widget| widget.worker.clone())
            }
        }
    }

    /// The widgets that answer `search`, the best first; all of them, in the
    /// gallery's order, without it.
    pub fn found(&self, search: Option<&str>) -> Vec<Widget> {
        let shown = self.shown();
        let said = search.unwrap_or_default();
        let words: Vec<String> = stems(said)
            .filter(|word| !FILLERS.contains(&word.as_str()))
            .collect();
        if words.is_empty() {
            return shown.widgets.clone();
        }
        let ranked = shown.widgets.iter();
        let ranked = ranked.map(|widget| (rank(widget, &words), widget));
        let mut ranked: Vec<_> = ranked.filter(|(rank, _)| *rank > 0).collect();
        ranked.sort_by_key(|(rank, _)| Reverse(*rank));
        ranked
            .into_iter()
            .map(|(_, widget)| widget.clone())
            .collect()
    }

    /// One widget with its settings, and the names those offer now. `mark` is
    /// the calling agent's: a worker says to it only what it may know.
    pub async fn one(&self, kind: &str, mark: Option<&Value>) -> Option<Widget> {
        self.kinds_with([kind]).await;
        let shown = self.shown();
        let widget = shown.widgets.iter().find(|widget| widget.kind == kind)?;
        let declared = shown.kinds.get(kind).map(|shape| shape.params.clone());
        let mut params = declared.unwrap_or_default();
        for param in &mut params {
            let Some(function_id) = param["fn"].as_str() else {
                continue;
            };
            let ask = Outgoing::new(function_id, json!({}), OPTIONS_TIMEOUT);
            match self.bus.call(ask.with_metadata(mark.cloned())).await {
                Ok(answer) => {
                    let options = answer["options"].as_array().into_iter().flatten();
                    param["options"] = options.take(MAX_OPTIONS).cloned().collect();
                }
                // The value is still a text its worker knows.
                Err(error) => tracing::debug!(%function_id, %error, "no options"),
            }
        }
        Some(Widget {
            params: Some(params),
            ..widget.clone()
        })
    }

    /// The kinds that go with a view and are not in it, the best first: of the
    /// workers it has, then of the questions it answers, then what waits for
    /// the person.
    pub fn fits(&self, view: &View) -> Vec<String> {
        let shown = self.shown();
        let has = |kind: &str| view.items.iter().any(|item| item.kind == kind);
        let workers = view.items.iter().filter_map(|item| self.worker(&item.kind));
        let workers: BTreeSet<_> = workers.collect();
        let there = shown.widgets.iter().filter(|widget| has(&widget.kind));
        let asks: BTreeSet<_> = there.flat_map(|widget| &widget.asks).collect();

        let others = shown.widgets.iter().filter(|widget| !has(&widget.kind));
        let mut ranked: Vec<_> = others
            .map(|widget| {
                let same = self.worker(&widget.kind);
                let same = same.is_some_and(|worker| workers.contains(&worker));
                let shared = widget.asks.iter().filter(|ask| asks.contains(ask)).count();
                let waits = widget.asks.iter().any(|ask| ask == "me");
                (same, shared, waits, widget)
            })
            .filter(|(same, shared, waits, _)| *same || *shared > 0 || *waits)
            .collect();
        ranked.sort_by_key(|(same, shared, waits, _)| Reverse((*same, *shared, *waits)));

        let mut fits: Vec<&Widget> = Vec::new();
        for (.., widget) in ranked {
            let of_one = fits.iter().filter(|fit| fit.worker == widget.worker);
            if of_one.count() < MAX_FITS_OF_ONE && fits.len() < MAX_FITS {
                fits.push(widget);
            }
        }
        fits.into_iter().map(|widget| widget.kind.clone()).collect()
    }
}

/// Words of a search that say nothing of what is looked for.
const FILLERS: [&str; 28] = [
    "a", "about", "all", "an", "and", "are", "at", "by", "can", "for", "how", "i", "in", "is",
    "it", "me", "my", "of", "on", "or", "see", "show", "that", "the", "to", "what", "which",
    "with",
];

/// The words of a text without their endings: "failing" and "failed" are one,
/// and so are "repository" and "repositories".
fn stems(text: &str) -> impl Iterator<Item = String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|word| !word.is_empty()).map(|word| {
        let word = word.to_lowercase();
        let cut = |end: &&str| word.strip_suffix(*end).filter(|stem| stem.len() > 2);
        let mut stem = ["ing", "ed", "es", "s", "e"].iter().find_map(cut);
        let mut letters: Vec<char> = stem.get_or_insert(&word).chars().collect();
        // "running" and "run".
        if letters.len() > 2 && letters[letters.len() - 1] == letters[letters.len() - 2] {
            letters.pop();
        }
        if let Some(last @ 'i') = letters.last_mut() {
            *last = 'y';
        }
        letters.into_iter().collect()
    })
}

/// How well a widget answers a search: every word it has counts, one in its
/// title or its kind more.
fn rank(widget: &Widget, words: &[String]) -> usize {
    let has = |text: &str, word: &str| {
        // A word may be half typed; two letters are a word of their own.
        stems(text).any(|had| had == word || (word.len() > 2 && had.starts_with(word)))
    };
    let name = format!("{} {}", widget.title, widget.kind);
    let rest = format!("{} {}", widget.blurb, widget.words.join(" "));
    let each = words.iter().map(|word| match () {
        () if has(&name, word) => 10 + 3,
        () if has(&rest, word) => 10 + 1,
        () => 0,
    });
    each.sum()
}

/// What `functions`, the engine's list, has for Home.
fn shown(functions: &Value) -> Shown {
    let rows = || functions.as_array().into_iter().flatten();
    let id = |row: &Value| row["function_id"].as_str().unwrap_or_default().to_string();
    let running: BTreeSet<String> = rows()
        .filter_map(|row| Some(id(row).split_once("::")?.0.to_string()))
        .collect();
    let own = TABLE.built_in.iter();
    let own = own.filter(|widget| widget.worker.as_ref().is_none_or(|w| running.contains(w)));
    let mut widgets: Vec<Widget> = own
        .map(|widget| Widget {
            kind: widget.kind.clone(),
            worker: widget.worker.clone(),
            title: widget.title.clone(),
            blurb: widget.blurb.clone(),
            icon: widget.icon.clone(),
            size: middle(&widget.sizes),
            sizes: widget.sizes.clone(),
            asks: widget.asks.clone(),
            words: widget.words.clone(),
            say: None,
            params: None,
        })
        .collect();

    let mut shapes = Vec::new();
    let mut apps: Vec<_> = rows()
        .filter_map(|row| {
            let ns = id(row).strip_suffix(NATIVE_UI)?.to_string();
            let declared = row["metadata"]["native_ui"]["widgets"].as_array()?;
            Some((ns, declared))
        })
        .collect();
    apps.sort_by(|a, b| a.0.cmp(&b.0));
    // One app a worker, whatever namespaces it runs in.
    apps.dedup_by(|a, b| a.0 == b.0);
    for (ns, declared) in apps {
        for (widget, shape) in declared.iter().filter_map(|widget| declares(&ns, widget)) {
            shapes.push((widget.kind.clone(), shape));
            widgets.push(widget);
        }
    }
    Shown {
        widgets,
        kinds: Kinds::with(shapes),
    }
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn texts(value: &Value) -> Option<Vec<String>> {
    let texts = value.as_array()?.iter().filter_map(text);
    Some(texts.collect())
}

/// A widget as its worker declares it. `None` for what is no declaration.
fn declares(ns: &str, widget: &Value) -> Option<(Widget, Shape)> {
    let kind = format!("{ns}/{}", text(&widget["id"])?);
    let sizes = texts(&widget["sizes"]).filter(|sizes| !sizes.is_empty())?;
    let size = text(&widget["size"]).filter(|size| sizes.contains(size));
    let size = size.unwrap_or_else(|| middle(&sizes));
    let params = widget["params"].as_array().cloned().unwrap_or_default();
    let title = line(widget["title"].as_str()?, MAX_TITLE);
    if title.is_empty() {
        return None;
    }
    let blurb = line(widget["blurb"].as_str().unwrap_or_default(), MAX_BLURB);
    let known = TABLE.declared.get(&kind);
    // What the declaration says of itself wins over the table.
    let asks = texts(&widget["asks"]).or_else(|| Some(known?.asks.clone()));
    let say = text(&widget["say"]).or_else(|| known?.say.clone());
    let say = say.or_else(|| plainly(&title, &params));
    let say = say.map(|say| line(&say, MAX_SAY));
    let widget = Widget {
        worker: Some(ns.to_string()),
        icon: text(&widget["icon"]).unwrap_or_default(),
        sizes: sizes.clone(),
        size: size.clone(),
        asks: asks.unwrap_or_else(|| guessed(&blurb)),
        words: known.map(|known| known.words.clone()).unwrap_or_default(),
        say: say.filter(|_| !params.is_empty()),
        params: None,
        kind,
        title,
        blurb,
    };
    let shape = Shape {
        sizes,
        size,
        params,
    };
    Some((widget, shape))
}

/// The settings of a widget that nobody wrote a sentence for. What a person
/// writes, or picks from a list of names, says by itself what it is.
fn plainly(title: &str, params: &[Value]) -> Option<String> {
    // The ones that are always there come first, so that no comma does.
    let sometimes = |param: &&Value| !param["when"].is_null() || !param["sizes"].is_null();
    let (some, always): (Vec<_>, Vec<_>) = params.iter().partition(sometimes);
    let mut said = String::new();
    for param in always.into_iter().chain(some) {
        let key = param["key"].as_str()?;
        let label = small(param["label"].as_str().unwrap_or(key));
        let part = match param["kind"].as_str().unwrap_or_default() {
            "toggle" => format!("{{{key}:with {label}|without {label}}}"),
            "text" | "from" | "many" => format!("{{{key}:}}"),
            _ => format!("{label} {{{key}:}}"),
        };
        let comma = if said.is_empty() { "" } else { ", " };
        said += &match sometimes(&param) {
            true => format!("[{comma}{part}]"),
            false => format!("{comma}{part}"),
        };
    }
    (!said.is_empty()).then(|| format!("{title}: {said}"))
}

/// A label in the middle of a sentence: its first letter small, unless the
/// second is a capital too, as in "CPU".
fn small(label: &str) -> String {
    let mut letters = label.chars();
    let first = letters.next();
    if letters.clone().next().is_some_and(char::is_uppercase) {
        return label.to_string();
    }
    let first = first.into_iter().flat_map(char::to_lowercase);
    first.chain(letters).collect()
}

/// The words of a blurb that say which question it answers.
const HINTS: [(&str, &[&str]); 6] = [
    (
        "me",
        &[
            "wait", "waits", "waiting", "needs", "asks", "approve", "yours",
        ],
    ),
    (
        "ok",
        &[
            "failed", "fails", "failing", "errors", "error", "health", "healthy", "broken", "late",
        ],
    ),
    (
        "run",
        &["running", "runs", "live", "now", "progress", "active"],
    ),
    (
        "code",
        &[
            "repository",
            "repositories",
            "branch",
            "commit",
            "commits",
            "pull",
            "code",
            "deploy",
        ],
    ),
    (
        "data",
        &[
            "database", "table", "tables", "files", "records", "rows", "bucket", "buckets",
        ],
    ),
    ("machine", &["cpu", "gpu", "disk", "machine", "temperature"]),
];

fn guessed(blurb: &str) -> Vec<String> {
    let blurb = blurb.to_lowercase();
    let words: BTreeSet<_> = blurb.split(|c: char| !c.is_alphanumeric()).collect();
    let hinted = HINTS
        .iter()
        .filter(|(_, hints)| hints.iter().any(|hint| words.contains(hint)));
    hinted.map(|(ask, _)| ask.to_string()).collect()
}
