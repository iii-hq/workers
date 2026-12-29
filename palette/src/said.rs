//! Chats found by what was said in them, which session-manager looks for in
//! every message: it may take long, so nothing else waits for it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use crate::bus::{Bus, absent};
use crate::engine::chat_row;
use crate::row::{Range, Row, Snippet};

const SEARCH: &str = "session::search";
/// One letter is in every message.
const SHORTEST: usize = 2;
/// What session-manager takes.
const LONGEST: usize = 256;
const WORDS: usize = 16;
const FOUND: usize = 30;
/// Whoever asked is answered without them after this.
const WAIT: Duration = Duration::from_secs(8);
/// How long one search is let run.
const TIMEOUT: Duration = Duration::from_secs(60);
/// UTF-16 units kept before the first match of a line, to read it in its
/// sentence and still have it on the screen.
const LEAD: usize = 24;

/// The chats that are Home's own.
const LIST: &str = "session::list";
const HOMES: usize = 100;
/// One of them listed is a lesser harm than none found.
const HOMES_WAIT: Duration = Duration::from_secs(2);

/// No answer in time.
#[derive(Debug, PartialEq, Eq)]
pub struct Late;

pub struct Said {
    bus: Arc<dyn Bus>,
    /// One search at a time. session-manager ends none that nobody waits for,
    /// and on an engine with many chats a person who types would pile them up.
    turn: Arc<Semaphore>,
    /// How many asked. Only the last one waits for its turn: what is typed
    /// makes the text before it of no use.
    asked: watch::Sender<u64>,
}

impl Said {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            turn: Arc::new(Semaphore::new(1)),
            asked: watch::Sender::new(0),
        }
    }

    /// The chats where `text` was said, the best first.
    pub async fn find(&self, text: &str) -> Result<Vec<Row>, Late> {
        // A text that is not looked for ends the wait of the one before too.
        let mut mine = 0;
        self.asked.send_modify(|asked| {
            *asked += 1;
            mine = *asked;
        });
        let long = text.chars().count();
        if !(SHORTEST..=LONGEST).contains(&long) {
            return Ok(Vec::new());
        }
        let words: Vec<_> = text.split_whitespace().take(WORDS).collect();
        let ask = json!({
            "query": words.join(" "),
            "limit": FOUND,
            "kinds": ["user"],
            "roots": true,
            "archived": "exclude",
        });
        let found = async { tokio::join!(self.search(ask, mine), self.homes()) };
        match tokio::time::timeout(WAIT, found).await {
            Ok((Some(Ok(answer)), homes)) => {
                let hits = answer["results"].as_array().into_iter().flatten();
                let hits = hits.filter(|hit| {
                    let id = hit["session_id"].as_str();
                    id.is_some_and(|id| !homes.contains(id))
                });
                Ok(hits.filter_map(chat).collect())
            }
            Ok((Some(Err(error)), _)) if absent(&error) => Ok(Vec::new()),
            Ok((Some(Err(error)), _)) => {
                tracing::warn!(%error, "what was said is not searched");
                Err(Late)
            }
            Ok((None, _)) | Err(_) => Err(Late),
        }
    }

    /// `None`: another one was asked for before this one, the `mine`th, had
    /// its turn.
    async fn search(&self, ask: Value, mine: u64) -> Option<Result<Value, Error>> {
        let mut asked = self.asked.subscribe();
        let turn = tokio::select! {
            biased;
            _ = asked.wait_for(|asked| *asked > mine) => return None,
            turn = self.turn.clone().acquire_owned() => turn,
        };
        let bus = self.bus.clone();
        // Has the turn until it ends, waited for or not.
        let search = tokio::spawn(async move {
            let answer = bus.call(SEARCH, ask, TIMEOUT).await;
            drop(turn);
            answer
        });
        Some(search.await.unwrap_or(Err(Error::Timeout)))
    }

    /// Home's own chat opens in Home, and a hit does not say whose it is.
    async fn homes(&self) -> HashSet<String> {
        let ask = json!({ "metadata": { "surface": "home" }, "limit": HOMES });
        let answer = self
            .bus
            .call(LIST, ask, HOMES_WAIT)
            .await
            .unwrap_or_default();
        let homes = answer["sessions"].as_array().into_iter().flatten();
        let homes = homes.filter(|chat| !chat["metadata"]["home"].is_null());
        homes
            .filter_map(|chat| chat["session_id"].as_str().map(Into::into))
            .collect()
    }
}

fn chat(hit: &Value) -> Option<Row> {
    let id = hit["session_id"].as_str()?;
    if hit["relation"].is_string() {
        return None;
    }
    let snippet = &hit["snippet"];
    let snippet = snippet["text"].as_str().map(|text| Snippet {
        text: text.to_string(),
        ranges: ranges(&snippet["ranges"]),
    });
    let row = chat_row(id, &hit["title"], &hit["updated_at"]);
    // Not of the "Untitled" that stands in for a blank one.
    let its_own = hit["title"].as_str() == Some(row.title.as_str());
    let title_ranges = its_own.then(|| ranges(&hit["title_ranges"]));
    Some(Row {
        title_ranges: title_ranges.unwrap_or_default(),
        snippet: snippet.map(closer),
        ..row
    })
}

fn ranges(value: &Value) -> Vec<Range> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// Cuts the start of a line whose first match is far into it: a row ends at its
/// right edge, and would hide why the chat was found.
fn closer(line: Snippet) -> Snippet {
    let first = line.ranges.first().map_or(0, |range| range[0]);
    if first <= LEAD + 1 {
        return line;
    }
    // From the start of a word when there is one before the match, never from
    // the middle of a character.
    let mut cut = None;
    let mut at = 0;
    for (byte, c) in line.text.char_indices() {
        if at >= first {
            break;
        }
        if at >= first - LEAD {
            let after = (byte + c.len_utf8(), at + c.len_utf16());
            if c == ' ' && after.1 <= first {
                cut = Some(after);
                break;
            }
            cut = cut.or(Some((byte, at)));
        }
        at += c.len_utf16();
    }
    let Some((byte, at)) = cut else {
        return line;
    };
    // The "…" takes one unit.
    let moved = |[start, end]: Range| [start + 1 - at, end + 1 - at];
    Snippet {
        text: format!("…{}", &line.text[byte..]),
        ranges: line.ranges.into_iter().map(moved).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, word: &str) -> (String, String) {
        let at = text.find(word).unwrap();
        let start = text[..at].encode_utf16().count();
        let end = start + word.encode_utf16().count();
        let line = closer(Snippet {
            text: text.into(),
            ranges: vec![[start, end]],
        });
        let units: Vec<_> = line.text.encode_utf16().collect();
        let [start, end] = line.ranges[0];
        (
            line.text.clone(),
            String::from_utf16(&units[start..end]).unwrap(),
        )
    }

    #[test]
    fn a_line_begins_near_its_match_at_a_word() {
        let near = "the palette opens";
        assert_eq!(cut(near, "palette").0, near);
        let (text, lit) = cut(
            "a long line about something else entirely, and then the palette",
            "palette",
        );
        assert_eq!(
            (text.as_str(), lit.as_str()),
            ("…entirely, and then the palette", "palette")
        );
    }

    #[test]
    fn a_line_without_spaces_is_cut_between_characters() {
        for shift in ["", "x"] {
            let (text, lit) = cut(&format!("{shift}{}match", "🎉".repeat(40)), "match");
            assert_eq!(lit, "match");
            assert!(text.starts_with("…🎉"), "{text}");
            assert!(text.encode_utf16().count() <= LEAD + 7, "{text}");
        }
    }
}
