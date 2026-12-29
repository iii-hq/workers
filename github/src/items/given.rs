//! What was last given out of each item, and when it is due again. Whoever asks
//! for one, a page or this worker's own look, gets an answer that is compared
//! with the one before it. So a change between a page's read and its observer is
//! told, and so is one that another window's read brought.

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::time::Instant;

use super::address::address;
use super::format::MergeState;
use super::on_change::{By, ItemsChanged, concerns};
use super::read::ReadResponse;
use super::shown::JUST;
use crate::reads::artifacts;
use crate::reads::kept::Order;
use crate::reads::who::digest;

/// Items remembered at once; the one given out longest ago goes first, and none
/// that somebody observes.
const MANY: usize = 500;
/// Ids that are read at their own pace. An item takes two points every minute at
/// most, so these take 2,400 an hour, half of what a login has. With more of them
/// open each waits longer, and together they take no more than that. What all
/// looks may use is less: see `reads::budget`.
pub(super) const MOST: usize = 20;
/// One that GitHub gave no answer for is asked for again after this. While the
/// limit is why, that asks GitHub nothing.
pub(super) const AGAIN: Duration = Duration::from_secs(60);
/// Whoever was told reads within this. That is no person who wants it anew.
const MOMENT: Duration = Duration::from_secs(5);
/// One that is not there, or not for this login, does not pass by itself.
const NOT_THERE: Duration = Duration::from_secs(15 * 60);

/// A look comes this much after an answer is over: a hair before that it would
/// get the same one again.
const SLACK: Duration = Duration::from_millis(100);

/// What tells an answer from another.
#[derive(Clone, PartialEq, Eq)]
struct Said {
    /// All but whether it can go in, and what can be done with it.
    rest: String,
    /// All of it. Nothing while GitHub works out whether it can go in: that is no
    /// news, and what it said before is what the next word is compared with.
    whole: Option<String>,
}

impl Said {
    fn is_other_than(&self, before: &Self) -> bool {
        let both = self.whole.as_ref().zip(before.whole.as_ref());
        self.rest != before.rest || both.is_some_and(|(now, before)| now != before)
    }
}

#[derive(Default)]
struct Given {
    /// Or why there is no answer. Nothing while GitHub never answered, and once
    /// something else told everybody to read again.
    said: Option<Said>,
    /// The read that it is of.
    asked: Option<Order>,
    /// GitHub worked out whether it can go in; and a page shows it so.
    unsettled: bool,
    shows_unsettled: bool,
    /// It was an older one, or none, because GitHub does not answer now.
    late: bool,
    /// How long from `at` until asking again makes sense. `costs`: that takes a
    /// point, so with many open it waits longer.
    stands: Duration,
    costs: bool,
    at: Option<Instant>,
    /// When a page got this answer last, and when one got another before it.
    out: Option<Instant>,
    older: Option<Instant>,
    /// When whoever has it open was told to read it.
    told: Option<Instant>,
}

impl Given {
    fn due(&self, open: usize) -> Option<Instant> {
        // The limit ends when it ends, and so does an outage.
        let open = if self.costs && !self.late { open } else { 0 };
        let crowd = u32::try_from(open.max(MOST)).unwrap_or(u32::MAX);
        // And that can be sooner than it said: somebody else signs in.
        let most = if self.late { AGAIN } else { Duration::MAX };
        let stands = self.stands.min(most);
        Some(self.at? + stands.saturating_mul(crowd) / MOST as u32 + SLACK)
    }
}

#[derive(Default)]
struct All {
    /// By id, in lower case.
    items: HashMap<String, Given>,
    /// Those that somebody observes.
    open: BTreeSet<String>,
}
static GIVEN: LazyLock<Mutex<All>> = LazyLock::new(Mutex::default);

fn given() -> MutexGuard<'static, All> {
    GIVEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// These are observed from now on, and no other.
pub(super) fn follow(open: &BTreeSet<String>) {
    given().open.clone_from(open);
}

/// An item that now has another answer than the last one that was given out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct News {
    /// Its id, and the one that it was asked for by when that is another.
    pub ids: Vec<String>,
}

static NEWS: LazyLock<broadcast::Sender<News>> = LazyLock::new(|| broadcast::channel(256).0);

pub(super) fn news() -> broadcast::Receiver<News> {
    NEWS.subscribe()
}

/// Every test has a day of its own, and the same items in it.
#[cfg(test)]
pub(crate) fn clear() {
    *given() = All::default();
}

/// How long until it is due, with so many items `open`. Nothing when that is
/// now, or nobody read it yet.
pub(super) fn left(id: &str, open: usize) -> Option<Duration> {
    let due = given().items.get(&id.to_ascii_lowercase())?.due(open)?;
    let left = due.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

/// The answer without the times of reading it, and without what moves by itself:
/// the address of a picture can carry a key that runs out. `repo` is as whoever
/// asked wrote it, or by an older name; the item says where it is.
fn said(answer: &ReadResponse) -> Said {
    let mut all = serde_json::to_value(answer).unwrap_or_default();
    if let Some(fields) = all.as_object_mut() {
        for time in ["read_at", "late", "refresh_after_ms"] {
            fields.remove(time);
        }
    }
    // The words of a problem say until when.
    for problem in all["problems"].as_array_mut().into_iter().flatten() {
        if let Some(fields) = problem.as_object_mut() {
            fields.retain(|name, _| name == "code");
        }
    }
    plain(&mut all);
    let whole = digest(&[&all.to_string()]);
    if let Some(fields) = all.as_object_mut() {
        fields.remove("can");
    }
    if let Some(item) = all["item"].as_object_mut() {
        item.remove("merge");
    }
    Said {
        rest: digest(&[&all.to_string()]),
        whole: (!is_unsettled(answer)).then_some(whole),
    }
}

fn is_unsettled(answer: &ReadResponse) -> bool {
    let merge = answer.item.merge.as_ref();
    merge.is_some_and(|merge| merge.state == MergeState::Unknown)
}

fn plain(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("avatar_url");
            fields.remove("repo");
            fields.values_mut().for_each(plain);
        }
        Value::Array(all) => all.iter_mut().for_each(plain),
        _ => {}
    }
}

/// An event goes out. Whoever reads because of it gets nothing from before it, so
/// that is where comparing goes on from: the same is not told once more. Not so
/// when it is `only_open`, which comes from comparing here.
///
/// Whoever has it open and reads because GitHub had a change is no person who
/// wants it. After a write somebody does want it, down to the last point.
pub(super) fn heard(event: &ItemsChanged, only_open: bool) {
    let mut given = given();
    let All { items, open } = &mut *given;
    let about = items.iter_mut().filter(|(id, _)| concerns(id, event));
    for (id, known) in about {
        let by_itself = event.by == By::Service && open.contains(id);
        known.told = by_itself.then(Instant::now);
        if !only_open {
            // Who is just about to observe has not heard it.
            known.older = known.older.max(known.out.take());
            (known.said, known.asked) = (None, None);
            known.shows_unsettled = false;
        }
    }
}

/// Whether whoever has it open was told to read it a moment ago.
pub(super) fn was_told(id: &str) -> bool {
    let told = given()
        .items
        .get(&id.to_ascii_lowercase())
        .and_then(|g| g.told);
    told.is_some_and(|at| at.elapsed() < MOMENT)
}

/// Somebody begins to observe these. What was told already they missed, when they
/// have read it just before that: they hear it once more.
pub(super) fn arrived(ids: &[String]) {
    for id in ids {
        let id_of = id.to_ascii_lowercase();
        let older = given().items.get(&id_of).and_then(|given| given.older);
        if older.is_some_and(|at| at.elapsed() < JUST) {
            tell(News {
                ids: vec![id.clone()],
            });
        }
    }
}

/// This answer goes out to whoever asked for `id`: `to_page`, or to this worker's
/// own look. `asked`: the read it is of.
pub(super) fn gave(id: &str, answer: &ReadResponse, asked: Order, to_page: bool) {
    let item = &answer.item;
    let mut ids = vec![item.id.clone()];
    if !id.eq_ignore_ascii_case(&item.id) {
        // It was asked for by an older name, or its host by another one.
        ids.push(id.to_string());
    }
    let late = answer.late.is_some();
    let stands = Duration::from_millis(answer.refresh_after_ms);
    let mut now = None;
    let mut moved = false;
    let mut first = false;
    for id in &ids {
        let mut given = given();
        let before = given.items.get_mut(&id.to_ascii_lowercase());
        // Nothing to compare it with, so nobody knows whether it moved.
        first |= before.as_ref().is_none_or(|before| before.said.is_none());
        if let Some(same) = before.filter(|before| before.asked == Some(asked)) {
            // The answer that everybody has. It is due when it was, unless GitHub
            // said since that it still stands.
            let is_due = same.due(MOST).is_none_or(|due| due <= Instant::now());
            if late || same.late || is_due {
                (same.at, same.stands) = (Some(Instant::now()), stands);
            }
            let now = to_page.then(Instant::now);
            if same.late != late {
                (moved, same.late) = (true, late);
                same.older = same.older.max(same.out);
                same.out = now;
            }
            same.out = now.or(same.out);
            same.shows_unsettled |= to_page && same.unsettled;
            continue;
        }
        drop(given);
        let said = now.get_or_insert_with(|| said(answer)).clone();
        let next = Given {
            unsettled: said.whole.is_none(),
            said: Some(said),
            asked: Some(asked),
            late,
            stands,
            costs: true,
            ..Given::default()
        };
        moved |= keep(id, next, to_page);
    }
    if moved || first {
        // It can be a new commit, and a page asks for the reports again then.
        artifacts::forget_before(asked);
    }
    if moved {
        tell(News { ids });
    }
}

/// There was no answer for `id`, with a code of the format.
pub(super) fn refused(id: &str, error: &Error, to_page: bool) {
    if address(id).is_none() {
        return;
    }
    let code = match error {
        Error::Remote { code, .. } => code.as_str(),
        _ => "unavailable",
    };
    let passes = matches!(code, "rate_limited" | "timeout" | "unavailable");
    let said = Said {
        rest: code.to_string(),
        whole: Some(String::new()),
    };
    // Whether somebody signed in again is nothing that GitHub is asked.
    let is_out = code == "not_signed_in";
    let next = Given {
        said: (!passes).then_some(said),
        late: passes,
        stands: if passes || is_out { AGAIN } else { NOT_THERE },
        costs: !is_out,
        ..Given::default()
    };
    if keep(id, next, to_page) {
        tell(News {
            ids: vec![id.to_string()],
        });
    }
}

/// Keeps what was given out, and says whether whoever has the one before it
/// should read again. Without `said` GitHub gave nothing new, and what it said
/// before is what the next answer is compared with.
fn keep(id: &str, mut next: Given, to_page: bool) -> bool {
    let id = id.to_ascii_lowercase();
    let mut given = given();
    let All { items, open } = &mut *given;
    let before = items.remove(&id);
    if items.len() >= MANY {
        let oldest = items.iter().filter(|(id, _)| !open.contains(*id));
        let oldest = oldest.min_by_key(|(_, known)| known.at);
        if let Some(oldest) = oldest.map(|(id, _)| id.clone()) {
            items.remove(&oldest);
        }
    }
    let now = Instant::now();
    next.at = Some(now);
    let mut moved = false;
    let mut out = None;
    if let Some(before) = before {
        let both = next.said.as_ref().zip(before.said.as_ref());
        let other = both.is_some_and(|(now, before)| now.is_other_than(before));
        let settled = next.said.is_some() && !next.unsettled;
        moved = other || next.late != before.late || (settled && before.shows_unsettled);
        match &mut next.said {
            Some(said) => {
                let known = || before.said.as_ref().and_then(|said| said.whole.clone());
                said.whole = said.whole.take().or_else(known);
            }
            None => {
                (next.said, next.asked) = (before.said, before.asked);
                next.unsettled = before.unsettled;
            }
        }
        next.shows_unsettled = next.unsettled && before.shows_unsettled;
        next.older = if moved {
            before.older.max(before.out)
        } else {
            before.older
        };
        next.told = before.told;
        out = before.out.filter(|_| !moved);
    }
    next.out = to_page.then_some(now).or(out);
    next.shows_unsettled |= to_page && next.unsettled;
    items.insert(id, next);
    moved
}

fn tell(news: News) {
    // Nobody listens before the worker is registered.
    let _ = NEWS.send(news);
}
