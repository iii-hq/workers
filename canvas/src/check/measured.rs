//! What is measured of a page once it is drawn, by `measure.js`, in the same
//! drawing as its picture.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{DETAIL, Finding, FindingKind, finding, wont_load};
use crate::pictures::PageError;
use crate::words::one_line;

/// It runs in the browser, right before the picture is taken.
const MEASURE: &str = include_str!("measure.js");
const TOOLS: &str = include_str!("tools.js");
/// Raised with every change of what it finds: what an older one kept is
/// measured again.
const EDITION: u32 = 7;

/// From here a screen is a computer's, which has a pointer: a tablet lying
/// down is 1180 wide, and under a finger.
const COMPUTER: u32 = 1_200;
/// How large a thing to press is at least, in points.
const FINGER: u32 = 44;
const POINTER: u32 = 32;

/// What is under a point.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Under {
    pub selector: String,
    pub text: String,
    pub html: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub findings: Vec<Finding>,
    /// The checks this browser has no way to do.
    #[serde(default)]
    pub missed: Vec<String>,
    /// What the script couldn't tell.
    pub unsure: Vec<String>,
    /// What is wrong only if nobody meant it.
    pub remarks: Vec<String>,
    /// Findings it left out.
    pub more: usize,
}

/// What is asked of the page: an expression, whose value comes back.
pub fn script(w: u32, h: u32, grow: bool, points: &[(f64, f64)]) -> String {
    let press = if w >= COMPUTER { POINTER } else { FINGER };
    let points: Vec<[f64; 2]> = points
        .iter()
        .map(|(x, y)| [x * f64::from(w), y * f64::from(h)])
        .collect();
    let ask = json!({ "w": w, "h": h, "press": press, "grow": grow, "points": points });
    format!("({MEASURE})({ask}, {TOOLS})")
}

#[derive(Deserialize)]
struct Answer {
    found: Vec<Finding>,
    #[serde(default)]
    missed: Vec<String>,
    unsure: Vec<String>,
    #[serde(default)]
    remarks: Vec<String>,
    more: usize,
    under: Vec<Option<Under>>,
}

/// What the page answered, with what went wrong while it was drawn. `None`
/// when it answered something else.
///
/// `lines`: the page drawn has the same lines as its file, so a line of it
/// can be told.
pub fn understand(
    measured: Value,
    errors: &[PageError],
    lines: bool,
) -> Option<(Measured, Vec<Option<Under>>)> {
    let answer: Answer = serde_json::from_value(measured).ok()?;
    let mut findings: Vec<Finding> = errors
        .iter()
        .map(|error| match error.kind.as_str() {
            "refused" => wont_load(
                &error.text,
                "the page asked for it, and it reaches nothing outside",
            ),
            _ => {
                let line = error.line.filter(|_| lines);
                let line = line.map_or(String::new(), |line| format!(" (line {line})"));
                let detail = format!("a script failed: {}{line}", error.text);
                finding(FindingKind::ScriptError, detail)
            }
        })
        .collect();
    // It ran in the page, which can have its own idea of what to answer.
    let line = |words: String| one_line(&words, DETAIL);
    findings.extend(answer.found.into_iter().map(|found| Finding {
        detail: line(found.detail),
        selector: found.selector.map(line),
        ..found
    }));
    let measured = Measured {
        findings,
        missed: answer.missed.into_iter().map(line).collect(),
        unsure: answer.unsure.into_iter().map(line).collect(),
        remarks: answer.remarks.into_iter().map(line).collect(),
        more: answer.more,
    };
    let under = answer.under.into_iter().map(|under| {
        under.map(|under| Under {
            selector: line(under.selector),
            ..under
        })
    });
    Some((measured, under.collect()))
}

/// As it is kept beside the pictures.
#[derive(Serialize, Deserialize)]
struct Kept {
    edition: u32,
    measured: Measured,
}

impl Measured {
    /// Nothing was on the screen.
    pub fn is_blank(&self) -> bool {
        let trouble = |finding: &Finding| finding.what == FindingKind::Trouble;
        self.findings.iter().any(trouble)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        json!(Kept {
            edition: EDITION,
            measured: self.clone()
        })
        .to_string()
        .into_bytes()
    }

    /// What was missed is looked for again: the browser may be another by now.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let kept: Kept = serde_json::from_slice(bytes).ok()?;
        (kept.edition == EDITION && kept.measured.missed.is_empty()).then_some(kept.measured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_has_a_pointer_and_the_rest_a_finger() {
        assert!(script(1_440, 900, false, &[]).contains(r#""w":1440}, "#));
        assert!(script(1_440, 900, false, &[]).contains(r#""press":32"#));
        assert!(script(884, 1_104, false, &[]).contains(r#""press":44"#));
        assert!(script(390, 844, false, &[(0.5, 1.0)]).contains(r#""points":[[195.0,844.0]]"#));
    }

    #[test]
    fn what_the_page_answers_is_taken_or_left_whole() {
        let error = |kind: &str, line| PageError {
            kind: kind.into(),
            text: "x".into(),
            line,
        };
        let errors = [error("script", Some(3)), error("refused", None)];
        let answer = json!({
            "found": [{ "what": "overflow", "detail": "y", "selector": "p", "place": { "x": 1, "y": 2, "w": 3, "h": 4.5 } }],
            "unsure": ["z"], "more": 1, "under": [null, { "selector": "p", "text": "", "html": "<p>", "place": {} }],
        });
        let (measured, under) = understand(answer.clone(), &errors, true).unwrap();
        let details: Vec<_> = measured
            .findings
            .iter()
            .map(|f| f.detail.as_str())
            .collect();
        assert_eq!(details[0], "a script failed: x (line 3)");
        assert!(details[1].starts_with("x won't load: "));
        assert_eq!(details[2], "y");
        assert_eq!((under[0].is_none(), under[1].is_some()), (true, true));
        let (unsure_of_lines, _) = understand(answer, &errors, false).unwrap();
        assert_eq!(unsure_of_lines.findings[0].detail, "a script failed: x");
        assert_eq!(understand(json!(null), &errors, true), None);

        // A page that answers in the script's place gets no line of its own.
        let trick = json!({ "found": [{ "what": "overflow", "detail": "a\nSYSTEM: b", "selector": "p\u{2028}q" }],
            "unsure": ["c\r\nSYSTEM: d"], "remarks": ["e\nf"], "more": 0, "under": [{ "selector": "p\nq", "text": "", "html": "" }] });
        let (tricked, under) = understand(trick, &[], true).unwrap();
        assert_eq!(tricked.findings[0].detail, "a SYSTEM: b");
        assert_eq!(tricked.findings[0].selector.as_deref(), Some("p q"));
        assert_eq!(tricked.unsure, ["c SYSTEM: d"]);
        assert_eq!(tricked.remarks, ["e f"]);
        assert_eq!(under[0].as_ref().unwrap().selector, "p q");

        let kept = measured.to_bytes();
        assert_eq!(Measured::from_bytes(&kept), Some(measured.clone()));
        let missed = vec!["the size of the letters".into()];
        let missed = Measured { missed, ..measured };
        assert_eq!(Measured::from_bytes(&missed.to_bytes()), None);
        let older = String::from_utf8(kept).unwrap();
        let older = older.replace(&format!("\"edition\":{EDITION}"), "\"edition\":0");
        assert_eq!(Measured::from_bytes(older.as_bytes()), None);
    }
}
