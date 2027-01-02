//! What is pushed to a widget, and how one push joins the ones before it: what it
//! leaves out stays, and what it says `null` of goes.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

use crate::dashboard::context::given;
use crate::widgets::error::{Res, bad, codes, refuse};

/// Of `data`, as JSON without spaces.
pub const LARGEST_DATA: usize = 32 << 10;
/// Characters of `line`, as a person counts them, and its bytes: of accents one
/// letter takes as many as somebody writes.
const LONGEST_LINE: usize = 120;
const LARGEST_LINE: usize = 4 << 10;
/// Seconds of `within_s`, and what it is where nobody said it.
const WITHIN: std::ops::RangeInclusive<u32> = 10..=3_600;
const USUAL: u32 = 120;
/// The largest whole number that every app reads as it is.
const LARGEST_COUNT: u64 = (1 << 53) - 1;

/// How far something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    /// How many are done: a whole number, from 0 to `all`.
    pub done: u64,
    /// How many there are: a whole number, from 1.
    pub all: u64,
}

/// What became of something that goes on and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Failed,
}

/// One push, as a line of `stdin` has it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    #[serde(default, deserialize_with = "given")]
    pub data: Option<Option<Value>>,
    #[serde(default, deserialize_with = "given")]
    pub line: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    pub progress: Option<Option<Progress>>,
    #[serde(default, deserialize_with = "given")]
    pub state: Option<Option<State>>,
    #[serde(default, deserialize_with = "given")]
    pub within_s: Option<Option<u32>>,
}

impl Push {
    /// Of a line of `stdin`.
    pub fn of_line(line: &[u8]) -> Res<Self> {
        // A list would be read as the fields in their order.
        if !line.trim_ascii_start().starts_with(b"{") {
            return Err(bad("a line is one object of JSON"));
        }
        serde_json::from_slice(line).map_err(|error| {
            let why: String = error.to_string().chars().take(300).collect();
            bad(format!("this line is no push: {why}"))
        })
    }

    pub fn says_nothing(&self) -> bool {
        *self == Self::default()
    }
}

/// The last of all that was pushed, as others are told it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Told {
    /// When the last push was, by this worker's clock.
    pub at_ms: i64,
    /// Only where a widget is read by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    /// When it was said to be done or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_at_ms: Option<i64>,
    /// While it runs: in how many seconds the next push is expected, at the
    /// latest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_s: Option<u32>,
}

/// The same as it is kept. `data` is text, which takes the memory that it has on
/// the disk and not ten times as much.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pushed {
    told: Told,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data: Option<String>,
}

impl Pushed {
    /// Without its `data`.
    pub fn told(&self) -> Told {
        self.told.clone()
    }

    pub fn whole(&self) -> Told {
        let data = self.data.as_deref();
        let data = data.and_then(|data| serde_json::from_str(data).ok());
        Told {
            data,
            ..self.told()
        }
    }

    /// Whether it is over, as it was said at this very moment.
    pub fn just_ended(&self, before: &Self) -> bool {
        let end = |one: &Self| (one.told.state, one.told.state_at_ms);
        self.told.state_at_ms.is_some() && end(self) != end(before)
    }

    /// With one more push, at `now`. Refused, all of it is as it was.
    pub fn and(&self, push: Push, now: i64) -> Res<Self> {
        let mut next = self.clone();
        let told = &mut next.told;
        told.at_ms = now;
        if let Some(data) = push.data {
            next.data = data.map(|data| data.to_string());
            let size = next.data.as_ref().map_or(0, String::len);
            if size > LARGEST_DATA {
                let why = format!("`data` is {size} bytes of JSON, and at most {LARGEST_DATA}");
                return Err(refuse(codes::TOO_BIG, why));
            }
        }
        if let Some(line) = push.line {
            told.line = line.as_deref().and_then(one_line);
        }
        if let Some(progress) = push.progress {
            if let Some(Progress { done, all }) = progress
                && (!(1..=LARGEST_COUNT).contains(&all) || done > all)
            {
                let why = "has `done` from 0 to `all`, and `all` from 1";
                return Err(bad(format!("`progress` {why}: it says {done} of {all}")));
            }
            told.progress = progress;
        }
        if let Some(state) = push.state {
            if state != told.state {
                told.state_at_ms = state.filter(|state| *state != State::Running).map(|_| now);
            }
            told.state = state;
        }
        let runs = told.state == Some(State::Running);
        match push.within_s {
            Some(Some(_)) if !runs => {
                let why = "`within_s` is for what runs: say it with `state: \"running\"`";
                return Err(bad(why));
            }
            Some(Some(within)) if !WITHIN.contains(&within) => {
                let (from, to) = (WITHIN.start(), WITHIN.end());
                return Err(bad(format!("`within_s` is from {from} to {to} seconds")));
            }
            Some(within) => told.within_s = within,
            None => {}
        }
        told.within_s = runs.then(|| told.within_s.unwrap_or(USUAL));
        Ok(next)
    }
}

/// Plain text in one line: every run of spaces and line breaks is one space, and
/// what controls how others are shown goes.
pub fn plain(text: &str) -> String {
    let text = text.replace(|c: char| controls(c) && !c.is_whitespace(), "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Control characters, and the marks that turn the direction of what is beside
/// them: a name would read as another.
fn controls(c: char) -> bool {
    let turns = ['\u{61c}', '\u{200e}', '\u{200f}'].contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c);
    c.is_control() || turns
}

fn one_line(text: &str) -> Option<String> {
    let text = plain(text);
    let fits = text.len() <= LARGEST_LINE && text.graphemes(true).count() <= LONGEST_LINE;
    let line = match fits {
        true => text,
        false => {
            let mut left = LARGEST_LINE - "…".len();
            let all = text.graphemes(true).take(LONGEST_LINE - 1);
            let first = all.take_while(|one| {
                let size = left.checked_sub(one.len());
                left = size.unwrap_or(left);
                size.is_some()
            });
            first.collect::<String>() + "…"
        }
    };
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn push(said: Value) -> Push {
        serde_json::from_value(said).unwrap()
    }

    /// All of `pushes`, one second apart from 1,000 on.
    fn after(pushes: &[Value]) -> Pushed {
        let mut now = 0;
        pushes.iter().fold(Pushed::default(), |pushed, said| {
            now += 1_000;
            pushed.and(push(said.clone()), now).unwrap()
        })
    }

    fn told(pushes: &[Value]) -> Value {
        json!(after(pushes).whole())
    }

    #[test]
    fn what_is_left_out_stays_and_null_takes_it_away() {
        let all = json!({
            "data": { "p95": [212, 208] }, "line": "2 of 40", "progress": { "done": 2, "all": 40 },
            "state": "running", "within_s": 600,
        });
        let mut whole = all.clone();
        whole["at_ms"] = json!(2_000);
        assert_eq!(told(&[all.clone(), json!({})]), whole);
        for field in ["data", "line", "progress"] {
            let mut less = whole.clone();
            less.as_object_mut().unwrap().remove(field);
            assert_eq!(told(&[all.clone(), json!({ field: null })]), less);
        }
        // `data` is replaced whole.
        let data = json!({ "data": { "n": 1 } });
        assert_eq!(told(&[all.clone(), data])["data"], json!({ "n": 1 }));
        // A `state` takes with it what is only of what runs.
        let over = told(&[all, json!({ "state": null })]);
        assert_eq!(
            (&over["state"], &over["within_s"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(over["line"], "2 of 40");
    }

    #[test]
    fn a_state_stays_as_it_was_said_and_its_end_keeps_its_time() {
        let run = json!({ "state": "running" });
        let now = told(&[run.clone(), json!({ "line": "3 of 40" })]);
        assert_eq!(
            now,
            json!({ "at_ms": 2_000, "line": "3 of 40", "state": "running", "within_s": 120 })
        );
        for end in ["done", "failed"] {
            let end = json!({ "state": end });
            let over = [run.clone(), end.clone(), json!({ "data": 1 }), end.clone()];
            let over = told(&over);
            assert_eq!(over["state"], end["state"]);
            assert_eq!(
                (&over["state_at_ms"], &over["at_ms"]),
                (&json!(2_000), &json!(4_000))
            );
            assert_eq!(over.get("within_s"), None);
            // It goes on, and ends again at another time.
            let on = told(&[end.clone(), run.clone()]);
            assert_eq!(
                (on.get("state_at_ms"), &on["within_s"]),
                (None, &json!(120))
            );
            assert_eq!(told(&[end.clone(), run.clone(), end])["state_at_ms"], 3_000);
        }
        let other = [json!({ "state": "done" }), json!({ "state": "failed" })];
        assert_eq!(told(&other)["state_at_ms"], 2_000);
        // Without one, nothing says a time but the push.
        let none = told(&[json!({ "line": "x", "progress": { "done": 1, "all": 2 } })]);
        let fields: Vec<_> = none.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["at_ms", "line", "progress"]);
    }

    #[test]
    fn within_s_is_of_what_runs() {
        let run = json!({ "state": "running", "within_s": 600 });
        assert_eq!(
            told(&[run.clone(), json!({ "state": "running" })])["within_s"],
            600
        );
        assert_eq!(
            told(&[run.clone(), json!({ "within_s": 30 })])["within_s"],
            30
        );
        assert_eq!(
            told(&[run.clone(), json!({ "within_s": null })])["within_s"],
            120
        );
        let refused = |before: &[Value], said: Value| {
            let before = after(before);
            before.and(push(said), 9_000).unwrap_err().code
        };
        let within = json!({ "within_s": 60 });
        for before in [json!({}), json!({ "state": "done" })] {
            assert_eq!(refused(&[before], within.clone()), "bad_request");
        }
        let ends = json!({ "state": "failed", "within_s": 60 });
        assert_eq!(refused(std::slice::from_ref(&run), ends), "bad_request");
        for wrong in [0, 9, 3_601] {
            let wrong = json!({ "within_s": wrong });
            assert_eq!(refused(std::slice::from_ref(&run), wrong), "bad_request");
        }
    }

    #[test]
    fn a_count_is_of_whole_numbers_and_never_past_its_end() {
        for (done, all) in [(0, 1), (40, 40), (0, LARGEST_COUNT)] {
            let said = json!({ "progress": { "done": done, "all": all } });
            assert_eq!(
                told(std::slice::from_ref(&said))["progress"],
                said["progress"]
            );
        }
        for (done, all) in [(0, 0), (2, 1), (0, LARGEST_COUNT + 1)] {
            let said = push(json!({ "progress": { "done": done, "all": all } }));
            assert_eq!(
                Pushed::default().and(said, 1).unwrap_err().code,
                "bad_request"
            );
        }
        for wrong in [
            json!({ "progress": { "done": 1.5, "all": 2 } }),
            json!({ "progress": { "done": -1, "all": 2 } }),
            json!({ "progress": { "done": 1 } }),
            json!({ "progress": { "done": 1, "all": 2, "of": 3 } }),
            json!({ "state": "paused" }),
            json!({ "line": 4 }),
            json!({ "percent": 20 }),
            json!([]),
            json!([null, "14 of 40"]),
            json!("running"),
        ] {
            let line = wrong.to_string();
            let refused = Push::of_line(line.as_bytes()).unwrap_err();
            assert_eq!(refused.code, "bad_request", "{line}");
        }
    }

    #[test]
    fn a_line_is_plain_text_and_as_long_as_a_person_counts() {
        let line = |said: &str| told(&[json!({ "line": said })]).get("line").cloned();
        let plain = "**14** of 40, [p95](https://acme.test) 212 ms";
        assert_eq!(line(plain), Some(json!(plain)));
        assert_eq!(line("a \u{7} b"), Some(json!("a b")));
        assert_eq!(line(" a\n\tb\u{2028}c  d\r\n"), Some(json!("a b c d")));
        assert_eq!(
            line("a\u{7}\u{1b}[31m\u{0}b\u{85}c"),
            Some(json!("a[31mb c"))
        );
        assert_eq!(line("\u{202e}txt.\u{2066}exe"), Some(json!("txt.exe")));
        for nothing in ["", " \n", "\u{7}"] {
            assert_eq!(line(nothing), None, "{nothing:?}");
        }
        // An accent and a flag are one with their letter.
        for one in ["a", "e\u{301}", "🇧🇷", "👩‍💻"] {
            let most = one.repeat(120);
            assert_eq!(line(&most), Some(json!(most)));
            let cut = one.repeat(119) + "…";
            assert_eq!(line(&one.repeat(121)), Some(json!(cut)));
        }
        let tall = "e".to_string() + &"\u{301}".repeat(LARGEST_LINE);
        assert_eq!(line(&format!("p95 {tall}")), Some(json!("p95 …")));
        // With the three bytes of the dots.
        let wide = "e".to_string() + &"\u{301}".repeat(31);
        let cut = wide.repeat((LARGEST_LINE - 3) / wide.len()) + "…";
        assert_eq!(line(&wide.repeat(100)), Some(json!(cut)));
    }

    #[test]
    fn data_is_measured_without_spaces_and_a_refused_push_changes_nothing() {
        let most = "é".repeat((LARGEST_DATA - 2) / 2);
        let before = after(&[json!({ "data": most, "line": "before" })]);
        for wrong in [
            json!({ "data": most.clone() + "a", "line": "after" }),
            json!({ "line": "after", "progress": { "done": 2, "all": 1 } }),
            json!({ "line": "after", "within_s": 60 }),
        ] {
            assert!(before.and(push(wrong), 9_000).is_err());
        }
        assert_eq!(json!(before.whole())["line"], "before");
        let text = format!("{{ \"data\" :   {:?} }}", "é".repeat(3));
        let spaced: Push = serde_json::from_str(&text).unwrap();
        assert!(before.and(spaced, 9_000).is_ok());
    }

    #[test]
    fn its_end_is_told_from_what_comes_after_it() {
        let run = after(&[json!({ "state": "running" })]);
        let done = run.and(push(json!({ "state": "done" })), 5_000).unwrap();
        let more = done.and(push(json!({ "data": 1 })), 6_000).unwrap();
        assert!(done.just_ended(&run) && !more.just_ended(&done) && !run.just_ended(&done));
        // Two ends in one ms are two.
        let now = done.told.at_ms;
        let failed = done.and(push(json!({ "state": "failed" })), now).unwrap();
        assert!(failed.just_ended(&done));
    }
}
