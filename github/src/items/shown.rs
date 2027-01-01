//! The lists that pages have on screen, and what a look has to say about them
//! beyond what it finds new against the look before it:
//!
//! - A page can have read its list in between, or while nobody observed. The
//!   first look has the change already, and the page has not. So whoever begins
//!   to observe is told what the lists that were given out just before did not
//!   have.
//! - A look has the rows that were updated last. What a list shows beyond those
//!   is asked for by id, since a check or a conflict brings no row back among
//!   them.
//! - A row that was read while GitHub worked out whether it can go in is owed the
//!   word, and so is a page that got no answer at all.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use super::ask::{Ask, Index};
use super::format::Kind;
use super::looks::{Look, Moved, Moving, ROWS, Row, news};
use super::on_change::{At, LEAST, OnChangeArgs};
use super::rows::checks_in;
use super::search::{ListRequest, Search};
use crate::reads::kept::{Got, Order};

/// Whoever reads and then observes does it within this.
pub(super) const JUST: Duration = Duration::from_secs(120);
/// Lists remembered at once; the one given out longest ago goes first.
const MANY: usize = 64;
/// A list that goes on failing is not told more seldom than this.
const SELDOM: Duration = Duration::from_secs(15 * 60);

/// A row beyond the look, as it was seen last.
struct Seen {
    row: Row,
    asked: Order,
}

struct List {
    source: String,
    kind: Kind,
    /// The same for the same question.
    question: String,
    /// Nobody was given a later answer to it: this is what is on a screen.
    newest: bool,
    /// Its repositories, by each name that is known. Without any it is over what
    /// concerns the account.
    places: Vec<At>,
    /// What was read before this is in it.
    asked: Order,
    /// What it shows. Nothing when GitHub did not answer.
    rows: Option<Arc<Look>>,
    /// It has no filter and is no later page, so what it does not have is new.
    plain: bool,
    /// By id: those that a look did not have.
    seen: HashMap<String, Seen>,
    /// Those that have their word since.
    settled: HashSet<String>,
    /// It was an older one, or none, because GitHub did not answer: its page is
    /// owed a word when that is over.
    owed: bool,
    /// How often that was told, and still it failed; and when it may be again.
    rang: u32,
    from: Instant,
    /// When it was given out last, and until when whoever asks still gets it.
    out: Instant,
    kept: Instant,
}

static SHOWN: Mutex<Vec<List>> = Mutex::new(Vec::new());

fn shown() -> MutexGuard<'static, Vec<List>> {
    SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every test has a day of its own.
#[cfg(test)]
pub(crate) fn clear() {
    shown().clear();
}

/// Whether it is what a look asks for, but for how many rows.
fn is_plain(ask: &Ask) -> bool {
    let words = |all: &[Search]| -> Vec<String> { all.iter().map(|s| s.words.clone()).collect() };
    let plain = ListRequest::plain(ask.request.kind).searches(&ask.repos);
    ask.request.cursor.is_none() && plain.is_ok_and(|plain| words(&plain) == words(&ask.searches))
}

impl List {
    fn new(ask: &Ask, host: &str, asked: Order) -> Self {
        let scopes = ask.repos.iter().map(|r| format!("{}/{}", r.owner, r.name));
        let now = Instant::now();
        Self {
            source: ask.host.source(),
            kind: ask.request.kind,
            question: ask.question().map(|q| q.to_string()).unwrap_or_default(),
            newest: true,
            places: scopes.flat_map(|scope| At::all(host, &scope)).collect(),
            asked,
            rows: None,
            plain: is_plain(ask),
            seen: HashMap::new(),
            settled: HashSet::new(),
            owed: false,
            rang: 0,
            from: now,
            out: now,
            kept: now,
        }
    }

    /// Whether somebody who comes now can have it: they just got it, or get it now.
    fn is_out(&self) -> bool {
        self.out.elapsed() < JUST || (self.newest && Instant::now() < self.kept)
    }

    /// Whether the look is over some of the same.
    fn is_under(&self, now: &Look) -> bool {
        if self.places.is_empty() || now.scopes.is_empty() {
            return self.places.is_empty() && now.scopes.is_empty();
        }
        let has = |at: &At| now.scopes.contains(&at.scope.to_ascii_lowercase());
        self.places.iter().any(has)
    }

    fn is_observed(&self, args: &OnChangeArgs) -> bool {
        let kind = args.kinds.as_ref().is_none_or(|k| k.contains(&self.kind));
        let place = match &args.places {
            None => self.places.is_empty(),
            Some(places) => self.places.iter().any(|at| places.iter().any(|p| p.is(at))),
        };
        args.has_lists() && kind && place
    }
}

/// A page gets this list. `parts`: what is known of its rows beside their plain
/// fields. `owed`: a part of it, or all, is an older one or missing, for a
/// reason that passes by itself.
pub(super) fn gave(
    ask: &Ask,
    host: &str,
    got: &Got<Index>,
    parts: &HashMap<String, Arc<Value>>,
    owed: bool,
) {
    if owed {
        return gave_none(ask);
    }
    let checks = |id: &str| {
        let checks = checks_in(parts.get(id)?);
        Some(Moving {
            was: checks.clone(),
            now: checks,
        })
    };
    let rows = Look::of(host, false, got, &ask.repos, checks);
    keep(List {
        rows: Some(Arc::new(rows)),
        kept: Instant::now() + got.value.left(got),
        ..List::new(ask, host, got.asked)
    });
}

/// A page gets none, or an old one, for a reason that passes by itself. Only a
/// look from now on can say that it is over.
pub(super) fn gave_none(ask: &Ask) {
    let host = ask.host.asked(None).name;
    keep(List {
        owed: true,
        ..List::new(ask, &host, Order::next())
    });
}

fn keep(mut list: List) {
    let mut shown = shown();
    let is_same = |known: &List| known.source == list.source && known.question == list.question;
    if let Some(n) = shown
        .iter()
        .position(|k| is_same(k) && k.asked == list.asked)
    {
        // The very one, for another window.
        shown[n].out = list.out;
        return;
    }
    let same = shown.iter_mut().filter(|known| is_same(known));
    for before in same {
        if before.newest && list.owed {
            list.rang = before.rang;
        }
        before.newest = false;
    }
    if list.rang > 0 {
        list.from += LEAST.saturating_mul(1 << list.rang.min(4)).min(SELDOM);
    }
    shown.retain(|known| known.newest || known.rows.is_some());
    if shown.len() >= MANY {
        let oldest = shown.iter().enumerate();
        let oldest = oldest.min_by_key(|(_, known)| (known.newest, known.out));
        if let Some(n) = oldest.map(|(n, _)| n) {
            shown.remove(n);
        }
    }
    shown.push(list);
}

/// What is no longer on a screen is forgotten: nobody observes it, and nobody is
/// about to.
pub(super) fn follow(args: &[OnChangeArgs]) {
    shown().retain(|list| {
        let is_observed = || args.iter().any(|args| list.is_observed(args));
        list.is_out() || (list.newest && is_observed())
    });
}

/// The rows of these lists, for what a look does not know yet.
pub(super) fn rows(source: &str, kind: Kind) -> Vec<Arc<Look>> {
    let shown = shown();
    let lists = shown.iter();
    let lists = lists.filter(|list| list.source == source && list.kind == kind);
    lists.filter_map(|list| list.rows.clone()).collect()
}

/// Whether a page got a list of these places just now, and it was a good one.
/// They are where it looked.
pub(super) fn just_gave(source: &str, kind: Kind, places: &[At]) -> bool {
    shown().iter().any(|list| {
        let there = match places {
            [] => list.places.is_empty(),
            places => list.places.iter().any(|at| places.iter().any(|p| p.is(at))),
        };
        let about = list.source == source && list.kind == kind && there;
        about && list.rows.is_some() && list.is_out()
    })
}

/// The ids of what lists show and this look has not, as many as one question
/// takes. With more of them those come first that were looked at longest ago, so
/// each waits longer and none is left out.
pub(super) fn beyond(source: &str, kind: Kind, now: &Look) -> Vec<String> {
    let shown = shown();
    let lists = shown.iter().filter(|list| {
        list.newest && list.source == source && list.kind == kind && list.is_under(now)
    });
    let mut all: HashMap<&String, Option<Order>> = HashMap::new();
    for list in lists {
        for (id, first) in list.rows.iter().flat_map(|look| &look.rows) {
            let seen = list.seen.get(id);
            let is_open = seen.map_or(first, |seen| &seen.row).open;
            if is_open && !now.rows.contains_key(id) {
                let asked = all.entry(id).or_default();
                *asked = (*asked).max(seen.map(|seen| seen.asked));
            }
        }
    }
    let mut all: Vec<(Option<Order>, &String)> = all.into_iter().map(|(id, at)| (at, id)).collect();
    all.sort();
    let all = all.into_iter().take(ROWS);
    all.map(|(_, id)| id.clone()).collect()
}

/// What pages miss that have a list from before `now`.
#[derive(Default)]
pub(super) struct Missed {
    pub news: BTreeSet<Moved>,
    /// Nobody can say what it is: they read again. Where they looked.
    pub again: Option<Vec<At>>,
}

/// `arrived`: somebody began to observe who can have such a list. The others
/// were told already what is only new to them. `back`: GitHub answers again, so
/// whoever waited for that waits no longer.
pub(super) fn missed(source: &str, kind: Kind, now: &Look, arrived: bool, back: bool) -> Missed {
    let mut missed = Missed::default();
    let mut shown = shown();
    for list in shown.iter_mut() {
        let about = list.source == source && list.kind == kind && list.is_under(now);
        if !about || list.asked >= now.asked {
            continue;
        }
        let late = arrived && list.is_out();
        if let Some(had) = list.rows.clone() {
            if late && list.plain {
                let news = news(std::slice::from_ref(&had), now, kind);
                missed.news.extend(news);
            }
            missed.news.extend(list.compare(&had, now, late));
        }
        // What was closed is only looked at beside what is open.
        let unsure = late && !(list.plain && list.rows.is_some());
        let may_ring = (list.owed || unsure) && list.from <= Instant::now();
        if !now.closed && (may_ring || (list.owed && back)) {
            let again = missed.again.get_or_insert_default();
            again.extend(list.places.iter().cloned());
            if list.rows.is_none() {
                list.owed = false;
                list.rang += 1;
                list.from = Instant::now() + LEAST;
            }
        }
    }
    missed
}

impl List {
    /// What a look says of the single rows that this one has.
    fn compare(&mut self, had: &Look, now: &Look, late: bool) -> Vec<Moved> {
        let mut news = Vec::new();
        for (id, row) in &now.rows {
            let first = had.rows.get(id).filter(|_| !now.closed);
            let waits = first.is_some_and(|first| first.unsettled) && !row.unsettled;
            if waits && self.settled.insert(id.clone()) && self.newest {
                news.push(now.moved(self.kind, had, row));
            }
        }
        for (id, row) in &now.rest {
            let Some(first) = had.rows.get(id) else {
                continue;
            };
            let seen = self.seen.get(id);
            if seen.is_some_and(|seen| seen.asked >= now.asked) {
                continue;
            }
            let before = seen.map_or(first, |seen| &seen.row);
            // GitHub has nothing under that id any more.
            let mut row = row.clone().unwrap_or_else(|| first.gone());
            row.settle(before);
            let other = row.is_other_than(before);
            let waits = first.unsettled && !row.unsettled;
            let settled = waits && self.settled.insert(id.clone());
            if (other || settled) && self.newest {
                news.push(now.moved(self.kind, had, &row));
            }
            let asked = now.asked;
            self.seen.insert(id.clone(), Seen { row, asked });
        }
        if late {
            let seen = self.seen.iter();
            let other = seen.filter(|(id, seen)| {
                let first = had.rows.get(*id);
                first.is_some_and(|first| seen.row.is_other_than(first))
            });
            news.extend(other.map(|(_, seen)| now.moved(self.kind, had, &seen.row)));
        }
        news
    }
}
