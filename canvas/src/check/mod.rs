//! What looks wrong with a screen. What the page itself tells is found here;
//! what only shows once it is drawn is measured in the browser (`measured`).

pub mod measured;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Res;
use crate::folder::Canvas;
use crate::functions::boards::heavy;
use crate::functions::view::leads_to;
use crate::page::has_scheme;
use crate::words::one_line;
use measured::Measured;

/// Findings of one screen in an answer.
const MOST: usize = 40;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// Its file can't be shown at all.
    Trouble,
    /// A script failed while the page was drawn.
    ScriptError,
    /// An address that gives nothing: only `assets/` and Google Fonts do.
    WontLoad,
    /// Too many letters, with its files in it, to be shown.
    TooHeavy,
    /// Goes past the frame of the screen.
    Overflow,
    /// Words cut off, and not by an ellipsis meant to be there.
    CutText,
    /// Words drawn over other words.
    TextOverText,
    /// Something to press that something else is over.
    Covered,
    /// Letters under 11 points.
    SmallText,
    /// Words too close in colour to what is behind them: under 4.5 to 1, or 3
    /// to 1 for large ones.
    LowContrast,
    /// Something to press that is hard to hit: under 44 points on a phone, 32
    /// on a computer.
    SmallTarget,
    /// A link to a screen that isn't here.
    DeadLink,
}

/// One thing that looks wrong.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    pub what: FindingKind,
    /// In plain words: what, where and how much.
    pub detail: String,
    /// A CSS selector that finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Where it is on the screen, in points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The report on one screen.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Checked {
    pub board: String,
    pub title: String,
    /// The worst first, 40 at most. Empty: nothing was found.
    pub findings: Vec<Finding>,
    /// Findings left out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: usize,
    /// What nobody can tell without looking: colours over a picture, or what
    /// the engine's browser has no way to check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cant_tell: Vec<String>,
    /// What is as it should be if you meant it: a page that goes on below the
    /// screen, a lower half with nothing in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remarks: Vec<String>,
    /// Why it wasn't drawn and measured, when it wasn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl Checked {
    /// What the page told, with what was measured once it was drawn.
    pub fn new(
        board: String,
        title: String,
        mut findings: Vec<Finding>,
        measured: Res<Option<Measured>>,
    ) -> Self {
        let (mut more, mut why_not) = (0, None);
        let (mut cant_tell, mut remarks) = (Vec::new(), Vec::new());
        match measured {
            Ok(None) => {}
            Ok(Some(measured)) => {
                // The page told of the same address already, and why.
                let known = |new: &Finding| {
                    let mut wont = findings
                        .iter()
                        .filter(|had| had.what == FindingKind::WontLoad);
                    let of = |finding: &Finding| {
                        let address = finding.detail.split(WONT_LOAD).next();
                        address.map(str::to_string)
                    };
                    new.what == FindingKind::WontLoad && wont.any(|had| of(had) == of(new))
                };
                let new: Vec<Finding> = measured
                    .findings
                    .into_iter()
                    .filter(|new| !known(new))
                    .collect();
                findings.extend(new);
                more = measured.more;
                cant_tell = [measured.missed, measured.unsure].concat();
                remarks = measured.remarks;
            }
            Err(refusal) => why_not = Some(refusal.message),
        }
        findings.sort_by_key(|finding| finding.what);
        more += findings.len().saturating_sub(MOST);
        findings.truncate(MOST);
        Self {
            board,
            title,
            findings,
            more,
            cant_tell,
            remarks,
            why_not,
        }
    }
}

/// Letters of what is said of one thing.
const DETAIL: usize = 400;
const WONT_LOAD: &str = " won't load: ";

fn wont_load(address: &str, why: &str) -> Finding {
    finding(FindingKind::WontLoad, format!("{address}{WONT_LOAD}{why}"))
}

fn finding(what: FindingKind, detail: String) -> Finding {
    Finding {
        what,
        // An address, or what a script threw, is of the page's writing.
        detail: one_line(&detail, DETAIL),
        selector: None,
        place: None,
    }
}

/// What can be told without drawing the page.
pub fn of_page(canvas: &Canvas, id: &str) -> Res<Vec<Finding>> {
    let board = canvas.board(id)?;
    let mut found = Vec::new();
    if let Some(trouble) = &board.trouble {
        found.push(finding(FindingKind::Trouble, trouble.clone()));
    }
    let Some(version) = board.version.as_deref().filter(|_| !board.is_picture()) else {
        return Ok(found);
    };
    let whole = canvas.whole(&canvas.version(version)?)?;
    for wont in &whole.wont_load {
        found.push(wont_load(&wont.address, wont.why));
    }
    if let Some(heavy) = heavy(&whole) {
        found.push(finding(FindingKind::TooHeavy, heavy));
    }
    let mut told: Vec<&str> = Vec::new();
    let facts = canvas.facts_of(id)?;
    for href in facts.iter().flat_map(|facts| facts.links()) {
        // `#top` is in the page, and an address of the web is somewhere else.
        let elsewhere =
            href.is_empty() || href.starts_with('#') || has_scheme(href) || href.starts_with("//");
        if !elsewhere && !told.contains(&href) && leads_to(canvas, href).is_none() {
            told.push(href);
            let detail = format!("a link goes to {href}, and no screen here has that name");
            found.push(finding(FindingKind::DeadLink, detail));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::testing::canvas;
    use crate::page::kind::tests::png;

    #[test]
    fn a_page_tells_what_is_wrong_with_it() {
        let box_ = canvas();
        box_.draw(
            "cart",
            "<a href=pay.html>1</a><a href=pay.html>2</a><a href=cart.html#x>3</a><a href='#'>4</a>\
             <a href='tel:1'>5</a><img src=https://a.test/x.png><img src=assets/gone.png>",
        );
        let found = |id: &str| -> Vec<FindingKind> {
            let id = id.to_string();
            let found = box_.with(|canvas| of_page(canvas, &id)).unwrap();
            found.into_iter().map(|finding| finding.what).collect()
        };
        use FindingKind::*;
        assert_eq!(found("cart"), [WontLoad, WontLoad, DeadLink]);
        box_.file("assets/big.png", [png(9, 9), vec![0; 1_600_000]].concat());
        box_.draw("heavy", "<img src=assets/big.png>");
        assert_eq!(found("heavy"), [TooHeavy]);
        box_.file("boards/bad.png", "no");
        assert_eq!(found("bad"), [Trouble]);
        box_.file("boards/still.png", png(9, 9));
        assert_eq!(found("still"), []);
    }

    #[test]
    fn the_worst_comes_first_and_the_rest_is_counted() {
        let many = (0..60).map(|n| finding(FindingKind::DeadLink, n.to_string()));
        let mut many: Vec<_> = many.collect();
        many.push(wont_load("https://a.test/x.png", "it is on the network"));
        let measured = Measured {
            findings: vec![
                finding(FindingKind::ScriptError, "it".into()),
                wont_load("https://a.test/x.png", "a script asked for it"),
                wont_load("https://a.test/y.png", "a script asked for it"),
            ],
            missed: vec!["words over words".into()],
            unsure: vec!["the contrast of \"Hi\"".into()],
            remarks: vec!["the page goes on below: fine if you meant it".into()],
            more: 2,
        };
        let checked = Checked::new("a".into(), "A".into(), many, Ok(Some(measured)));
        let first = checked.findings.iter().take(4).map(|finding| finding.what);
        use FindingKind::*;
        assert_eq!(
            first.collect::<Vec<_>>(),
            [ScriptError, WontLoad, WontLoad, DeadLink]
        );
        assert_eq!((checked.findings.len(), checked.more), (MOST, 25));
        assert_eq!((checked.cant_tell.len(), checked.why_not), (2, None));
        assert_eq!(checked.remarks.len(), 1, "a remark is no finding");
    }
}
