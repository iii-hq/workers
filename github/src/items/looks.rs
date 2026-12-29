//! What the lists that something observes look like at GitHub, one look after
//! another, and what changed in between. No page asks by itself in the meantime,
//! so it looks as often as a list says that asking again makes sense, and at all
//! that a row shows.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use iii_sdk::errors::Error;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::ask::{Ask, Index};
use super::format::{Checks, Kind, id_of};
use super::given::AGAIN;
use super::me::{Host, Me, hosts};
use super::names;
use super::on_change::{At, By, ItemsChanged, LEAST, OnChangeArgs, noticed};
use super::parts::{moving, parts};
use super::problems::moment;
use super::rows::{checks_in, merges, shown as shown_in};
use super::search::{ListRequest, PLACES, Place, StateFilter};
use super::shown;
use crate::config::Config;
use crate::reads::budget;
use crate::reads::facts::{some, text};
use crate::reads::gh::{Repo, failure};
use crate::reads::item;
use crate::reads::kept::{Got, Order};
use crate::reads::who::digest;
use crate::repo::is_name;

/// One question: what is open of a kind, in these repositories of a host, or
/// what concerns the account. Or `closed`: what was closed there last.
#[derive(Clone)]
struct Question {
    host: Host,
    kind: Kind,
    repos: Vec<Repo>,
    closed: bool,
    /// Asked for beside what was closed: open rows that lists show and the look
    /// at what is open does not have, by GitHub's id.
    rest: Vec<String>,
}

/// As few questions as cover what is observed.
fn questions(hosts: &[Host], args: &[OnChangeArgs]) -> Vec<Question> {
    let mut all = Vec::new();
    for host in hosts {
        for kind in [Kind::PullRequest, Kind::Issue] {
            let of_kind = |a: &&OnChangeArgs| {
                a.has_lists() && a.kinds.as_ref().is_none_or(|k| k.contains(&kind))
            };
            let wanted: Vec<&OnChangeArgs> = args.iter().filter(of_kind).collect();
            let places = wanted.iter().flat_map(|a| a.places.iter().flatten());
            // In the order in which a list asks for them: it is one question.
            let scopes: BTreeMap<String, &str> = places
                .filter(|at| host.is_called(&at.host))
                .map(|at| (at.scope.to_ascii_lowercase(), at.scope.as_str()))
                .collect();
            let repos: Vec<Repo> = scopes
                .into_values()
                .filter_map(|scope| scope.split_once('/'))
                .filter(|(owner, name)| is_name(owner) && is_name(name))
                .map(|(owner, name)| Repo {
                    host: host.told.clone(),
                    owner: owner.to_string(),
                    name: name.to_string(),
                })
                .collect();
            let one = |repos: Vec<Repo>| Question {
                host: host.clone(),
                kind,
                repos,
                closed: false,
                rest: Vec::new(),
            };
            all.extend(repos.chunks(PLACES).map(|repos| one(repos.to_vec())));
            if wanted.iter().any(|a| a.places.is_none()) {
                all.push(one(Vec::new()));
            }
        }
    }
    all
}

/// The most rows that a list can have. For GitHub's points they are no more than
/// one row, and a list of as many is the same question.
pub(super) const ROWS: usize = 100;

/// The first page of an answer. Of what is open it is the question a list asks:
/// whichever of the two asks first, the other has the answer.
pub(super) struct Look {
    host: String,
    pub closed: bool,
    pub asked: Order,
    /// The repositories it was over, by each name that is known, in lower case.
    /// Nothing when it was over what concerns the account.
    pub scopes: BTreeSet<String>,
    /// By GitHub's id.
    pub rows: HashMap<String, Row>,
    /// There are others after these.
    more: bool,
    /// What was asked for by id, and nothing for what is gone.
    pub rest: Vec<(String, Option<Row>)>,
    /// How long until looking again makes sense, as a list says it.
    wait: Duration,
}

#[derive(Clone)]
pub(super) struct Row {
    scope: String,
    number: u64,
    updated: String,
    pub open: bool,
    stamp: String,
    /// Whether it can go in, as GitHub knew it last.
    merges: Option<String>,
    /// GitHub worked that out again when this was read.
    pub unsettled: bool,
    /// Of one that a list has on screen, and only while they run or failed.
    checks: Option<Moving>,
}

/// The checks of a row.
#[derive(Clone)]
pub(super) struct Moving {
    /// As the last list had them that read them.
    pub was: Checks,
    pub now: Checks,
}

impl Row {
    fn read(node: &Value, checks: Option<Moving>) -> Option<Self> {
        let state = some(&node["state"]).or_else(|| some(&node["issueState"]));
        let open = state.is_none_or(|state| state == "OPEN");
        let merges = merges(node);
        Some(Self {
            scope: some(&node["repository"]["nameWithOwner"])?,
            number: node["number"].as_u64()?,
            updated: text(&node["updatedAt"]),
            open,
            stamp: shown_in(node),
            unsettled: open && merges.is_none(),
            merges,
            checks,
        })
    }

    /// What is left of it once GitHub has nothing under its id any more.
    pub fn gone(&self) -> Self {
        Self {
            open: false,
            stamp: format!("gone {}", self.stamp),
            unsettled: false,
            checks: None,
            ..self.clone()
        }
    }

    /// While GitHub works out whether it can go in, the word of before stands:
    /// that nobody knows it is no news.
    pub fn settle(&mut self, before: &Self) {
        if self.merges.is_none() {
            self.merges = before.merges.clone();
        }
    }

    pub fn is_other_than(&self, before: &Self) -> bool {
        let moved = self.checks.as_ref().is_some_and(|checks| {
            // The look before may have been before any list.
            let was = before.checks.as_ref().map_or(&checks.was, |c| &c.now);
            *was != checks.now
        });
        let merges = self.merges.as_ref().zip(before.merges.as_ref());
        moved || self.stamp != before.stamp || merges.is_some_and(|(now, was)| now != was)
    }
}

async fn look(cfg: &Config, q: &Question) -> Result<Look, Error> {
    let mut request = ListRequest::plain(q.kind);
    request.limit = Some(ROWS);
    if q.closed {
        // For GitHub, what was merged is closed too.
        request.state = Some(StateFilter::All);
        request.search = Some("is:closed".into());
    }
    let searches = request.searches(&q.repos)?;
    let ask = Ask {
        request,
        host: q.host.clone(),
        repos: q.repos.clone(),
        places: vec![Place::Start; searches.len()],
        searches,
        rest: q.rest.clone(),
    };
    let (me, got) = ask.read(cfg).await?;
    if let Some(why) = &got.late {
        return Err(failure("github_error", why.message.clone()));
    }
    let edges = got.value.streams.iter().flat_map(|s| &s.edges);
    let nodes: Vec<&Value> = if q.closed {
        got.value.rest.iter().collect()
    } else {
        edges.map(|(_, node)| node).collect()
    };
    // The same read as the list's, whichever of the two comes first.
    let mut checks: HashMap<String, Moving> = HashMap::new();
    let moving = moving(&me, &nodes);
    let rows: Vec<&Value> = moving.iter().map(|(row, _)| *row).collect();
    let host = q.host.told.as_deref();
    let now = parts(cfg, host, &me, &ask.request, &rows, false).await;
    for (row, was) in moving {
        if let Some((id, now)) = now.known.get_key_value(&text(&row["id"])) {
            let now = checks_in(now);
            checks.insert(id.clone(), Moving { was, now });
        }
    }
    let mut checks = |id: &str| checks.remove(id);
    let rest = q.rest.iter().zip(&got.value.rest);
    let rest = rest.map(|(id, node)| (id.clone(), Row::read(node, checks(id))));
    let rest = rest.collect();
    Ok(Look {
        rest,
        ..Look::of(&me.host, q.closed, &got, &q.repos, checks)
    })
}

impl Look {
    /// What an answer has, for comparing it. `checks`: those of a row, by its id.
    pub fn of(
        host: &str,
        closed: bool,
        got: &Got<Index>,
        repos: &[Repo],
        mut checks: impl FnMut(&str) -> Option<Moving>,
    ) -> Self {
        let nodes = got.value.streams.iter().flat_map(|s| &s.edges);
        let rows = nodes.filter_map(|(_, node)| {
            let id = some(&node["id"])?;
            let row = Row::read(node, checks(&id))?;
            Some((id, row))
        });
        let now = names::now(host, repos);
        let scopes = now.iter().chain(repos);
        let scopes = scopes.map(|r| format!("{}/{}", r.owner, r.name));
        Self {
            host: host.to_string(),
            closed,
            asked: got.asked,
            scopes: scopes.map(|name| name.to_ascii_lowercase()).collect(),
            rows: rows.collect(),
            more: got.value.streams.iter().any(|s| s.more),
            rest: Vec::new(),
            wait: got.value.left(got),
        }
    }

    /// Takes over from what was read before it what GitHub works out again.
    fn settle(&mut self, before: &[Arc<Look>]) {
        let mut before: Vec<&Arc<Look>> = before.iter().collect();
        before.retain(|look| look.asked < self.asked);
        before.sort_by_key(|look| std::cmp::Reverse(look.asked));
        for (id, row) in &mut self.rows {
            for known in before.iter().filter_map(|look| look.rows.get(id)) {
                row.settle(known);
            }
        }
    }

    /// The change of one row since `before`, for whoever is told of it.
    pub fn moved(&self, kind: Kind, before: &Look, row: &Row) -> Moved {
        let checks = row.checks.as_ref().map(|checks| &checks.now);
        let now = format!("{} {:?} {checks:?}", row.stamp, row.merges);
        self.told(kind, row, format!("{:?} {now}", before.asked))
    }

    fn told(&self, kind: Kind, row: &Row, stamp: String) -> Moved {
        Moved {
            host: self.host.clone(),
            scope: row.scope.clone(),
            kind: kind.name(),
            id: id_of(kind, &self.host, &row.scope, row.number),
            stamp,
        }
    }

    /// Whether it would have had this, also when the repository had another
    /// name then.
    fn is_over(&self, row: &Row) -> bool {
        let has = |name: &str| self.scopes.contains(&name.to_ascii_lowercase());
        self.scopes.is_empty()
            || has(&row.scope)
            || names::all(&self.host, &row.scope).iter().any(|n| has(n))
    }

    /// It may be there, after the last one that this has.
    fn is_past_the_end(&self, row: &Row) -> bool {
        let last = self.rows.values().map(|row| row.updated.as_str()).min();
        self.more && last.is_none_or(|last| row.updated.as_str() <= last)
    }
}

/// A question that was asked, and what the next answer is compared with.
#[derive(Clone)]
struct Known {
    /// The same for the same question.
    key: String,
    /// Of whose repositories another question may have some too.
    about: (String, Kind, bool),
    closed: bool,
    looks: Vec<Arc<Look>>,
    /// The last look got no answer, or there was none yet.
    late: bool,
    due: Instant,
}

impl Question {
    fn key(&self) -> String {
        let repos: Vec<String> = self.repos.iter().map(|r| r.lower().full()).collect();
        let (source, closed) = (self.host.source(), self.closed);
        format!("{source}/{:?}/{closed}/{repos:?}", self.kind)
    }

    fn about(&self) -> (String, Kind, bool) {
        (self.host.source(), self.kind, self.repos.is_empty())
    }

    /// Where it asks, by every name. For what concerns the account that is
    /// nowhere, so everybody reads again when its host is back, github.com's too.
    fn places(&self) -> Vec<At> {
        let host = self.host.asked(None).name;
        let scopes = self.repos.iter().map(|r| format!("{}/{}", r.owner, r.name));
        scopes.flat_map(|scope| At::all(&host, &scope)).collect()
    }

    /// Whether the last look at this question got no answer, if there was one.
    fn was_late(&self, earlier: &[Known]) -> Option<bool> {
        let (key, about) = (self.key(), self.about());
        let same = earlier.iter().find(|known| known.key == key);
        let mut others = earlier.iter().filter(|known| known.about == about);
        let any = || {
            others
                .next()
                .map(|one| one.late || others.any(|known| known.late))
        };
        same.map(|known| known.late).or_else(any)
    }

    /// This question as it stands: what is known while it is not due, or `now`,
    /// a new look. What that brought goes to `changed`.
    async fn stands(
        &self,
        cfg: &Config,
        earlier: &[Known],
        now: bool,
        changed: &mut BTreeSet<Moved>,
    ) -> Known {
        let (key, about) = (self.key(), self.about());
        let same = earlier.iter().find(|known| known.key == key);
        if let Some(waits) = same.filter(|known| !now && Instant::now() < known.due) {
            return waits.clone();
        }
        let used_up = |me: Arc<Me>| budget::used_up_by(cfg, self.host.told.as_deref(), &me.key);
        let found = if self.host.me(cfg).await.ok().and_then(used_up).is_some() {
            None
        } else {
            Some(look(cfg, self).await)
        };
        // What is closed now can have been open before.
        let before = earlier.iter().filter(|known| known.about == about);
        let before = before.filter(|known| self.closed || !known.closed);
        let mut once: Vec<Arc<Look>> = Vec::new();
        for look in before.flat_map(|known| known.looks.clone()) {
            if !once.iter().any(|known| Arc::ptr_eq(known, &look)) {
                once.push(look);
            }
        }
        let (looks, late, wait) = match found {
            Some(Ok(mut look)) => {
                // The first look knows no word yet, and a page can.
                let pages = shown::rows(&self.host.source(), self.kind);
                look.settle(&[&once[..], &pages[..]].concat());
                let news = news(&once, &look, self.kind);
                if !news.is_empty() {
                    super::forget_before(look.asked);
                    item::KEPT.forget_before(look.asked);
                }
                changed.extend(news);
                let wait = look.wait;
                // One that a list kept can be older than what is known: then the
                // next is compared with both. A change can be told twice so, and
                // none is lost.
                once.retain(|known| known.asked > look.asked);
                once.push(Arc::new(look));
                (once, false, wait)
            }
            Some(Err(e)) => {
                tracing::debug!(error = %e, "a look for the lists on screen failed");
                // Not as long as the limit says: it can be over sooner, and until
                // then this asks GitHub nothing.
                (once, true, AGAIN)
            }
            // The looks have used what they may. Of a question that is new
            // nothing is known to compare with later, so it counts as late: when
            // it is looked at, everybody reads again.
            None => (once, same.is_none_or(|known| known.late), AGAIN),
        };
        Known {
            key,
            about,
            closed: self.closed,
            looks,
            late,
            due: Instant::now() + wait,
        }
    }

    /// Looks, and tells at once what changed. An open one that is past the
    /// first page is not seen to be closed there. Then the last ones that were
    /// closed are looked at too.
    async fn answer(
        self,
        cfg: Arc<Config>,
        earlier: Arc<Vec<Known>>,
        told: UnboundedSender<ItemsChanged>,
        arrived: bool,
    ) -> Vec<Known> {
        let mut changed = BTreeSet::new();
        let was_late = self.was_late(&earlier);
        let open = self.stands(&cfg, &earlier, false, &mut changed).await;
        // A list can say so when GitHub stops answering, and that it is over.
        let was_late = was_late.or_else(|| {
            // Nobody looked before. A page can have a good list all the same.
            let gave = || shown::just_gave(&self.host.source(), self.kind, &self.places());
            (arrived && gave()).then_some(false)
        });
        let back = was_late == Some(true) && !open.late;
        let mut again = was_late
            .filter(|was| *was != open.late)
            .map(|_| self.places());
        let has_more = |known: &Known| known.looks.iter().any(|look| look.more);
        let (about, kind) = (self.about(), self.kind);
        let same = earlier.iter().filter(|known| known.about == about);
        let same: Vec<&Known> = same.collect();
        let more = has_more(&open);
        // All of them fit now: once more, for what was closed until then.
        let last = !more && same.iter().any(|k| !k.closed && has_more(k));
        // When that failed, open ones still wait to be compared with it.
        let mut closed = same.iter().filter(|k| k.closed);
        let waits = closed.any(|k| k.looks.iter().any(|look| !look.closed));
        let newest = |known: &Known| {
            let looks = known.looks.iter().filter(|_| !known.late);
            looks.max_by_key(|look| look.asked).cloned()
        };
        let rest = newest(&open).filter(|look| look.more);
        let rest = rest.map_or_else(Vec::new, |look| shown::beyond(&about.0, kind, &look));
        let mut all = vec![open];
        if more || last || waits {
            let closed = Self {
                closed: true,
                rest,
                ..self
            };
            let closed = closed.stands(&cfg, &earlier, last, &mut changed);
            all.push(closed.await);
        }
        // Now what a page has that read its list before this, and that no look
        // before could compare it with.
        for now in all.iter().filter_map(newest) {
            let missed = shown::missed(&about.0, kind, &now, arrived, back);
            if !missed.news.is_empty() || missed.again.is_some() {
                super::forget_before(now.asked);
                item::KEPT.forget_before(now.asked);
            }
            changed.extend(missed.news);
            if let Some(at) = missed.again {
                again.get_or_insert_default().extend(at);
            }
        }
        for event in events(changed) {
            // Nobody hears it when the worker ends.
            let _ = told.send(event);
        }
        if let Some(mut places) = again {
            let mut there = BTreeSet::new();
            places.retain(|at| there.insert((at.host.clone(), at.scope.to_ascii_lowercase())));
            let _ = told.send(noticed("again", Vec::new(), places));
        }
        all
    }
}

/// What was observed at the last look.
#[derive(Default)]
pub(super) struct Looks {
    known: Vec<Known>,
    /// gh's own host did not say its name the last time, so no list of it could
    /// be read either.
    unnamed: Option<bool>,
}

impl Looks {
    /// Looks at everything that is observed and due, tells what changed since
    /// the last time, and says how long to wait for the next. `arrived`: somebody
    /// began to observe, and may have a list from before the last look.
    ///
    /// The observers' repositories are one question, so it is another one when
    /// an observer comes or goes. What an earlier one had of the same
    /// repositories is compared with all the same: nobody misses a change
    /// because of somebody else. All questions are asked at the same time: a
    /// host that is silent keeps back no news of another.
    pub async fn round(
        &mut self,
        cfg: &Arc<Config>,
        args: &[OnChangeArgs],
        told: &UnboundedSender<ItemsChanged>,
        arrived: bool,
    ) -> Duration {
        let arrived = arrived || self.known.is_empty();
        shown::follow(args);
        if !args.iter().any(OnChangeArgs::has_lists) {
            *self = Self::default();
            return LEAST;
        }
        let (mut hosts, unnamed) = hosts(cfg).await;
        let silent = unnamed.is_some();
        if self
            .unnamed
            .replace(silent)
            .is_some_and(|was| was != silent)
        {
            // What is on it nobody can say: it may be about any list.
            let _ = told.send(noticed("again", Vec::new(), Vec::new()));
        }
        let earlier = Arc::new(std::mem::take(&mut self.known));
        let mut most = LEAST;
        if unnamed.is_some() {
            // Without the name of gh's own host nobody knows what is on it. What
            // is known of it stays until it answers.
            let own = Host::unnamed().source();
            hosts.retain(|host| host.source() != own);
            most = AGAIN;
            let due = Instant::now() + most;
            let stays = earlier.iter().filter(|known| known.about.0 == own);
            let stays = stays.map(|known| Known {
                due,
                ..known.clone()
            });
            self.known.extend(stays);
        }
        let mut asking = JoinSet::new();
        for q in questions(&hosts, args) {
            let answer = q.answer(cfg.clone(), earlier.clone(), told.clone(), arrived);
            asking.spawn(budget::by_itself(answer));
        }
        while let Some(known) = asking.join_next().await {
            match known {
                Ok(known) => self.known.extend(known),
                Err(e) => tracing::warn!(error = %e, "a look for the lists on screen broke off"),
            }
        }
        let due = self.known.iter().map(|known| known.due).min();
        let wait = due.map_or(most, |due| due.saturating_duration_since(Instant::now()));
        let wait = if unnamed.is_some() {
            wait.min(most)
        } else {
            wait
        };
        wait.max(Duration::from_secs(1))
    }
}

/// An item that changed: its host, repository, kind and number, and what tells
/// this change from another.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Moved {
    host: String,
    scope: String,
    kind: &'static str,
    id: String,
    stamp: String,
}

/// What `now` has that the looks before it had otherwise. One that a list kept
/// can be older than what is known: then it brings nothing.
pub(super) fn news(before: &[Arc<Look>], now: &Look, kind: Kind) -> Vec<Moved> {
    let older = before.iter().filter(|before| before.asked < now.asked);
    let changed = older.flat_map(|before| {
        if now.closed {
            closed(before, now, kind)
        } else {
            moved(before, now, kind)
        }
    });
    changed.collect()
}

/// What is new, what is no longer open, and what was updated, of the
/// repositories that both looks were over. Not what only left the page, or came
/// into it, because something else did.
fn moved(before: &Look, now: &Look, kind: Kind) -> Vec<Moved> {
    let came = now.rows.iter().filter(|(id, row)| {
        let known = before.rows.get(*id);
        known.map_or_else(
            || before.is_over(row) && !before.is_past_the_end(row),
            |known| row.is_other_than(known),
        )
    });
    let went = before.rows.iter().filter(|(id, row)| {
        !now.rows.contains_key(*id) && now.is_over(row) && !now.is_past_the_end(row)
    });
    let went = went.map(|(_, row)| now.told(kind, row, format!("gone {}", row.stamp)));
    let came = came.map(|(_, row)| now.moved(kind, before, row));
    came.chain(went).collect()
}

/// What is closed `now`, and was open `before` or not among the last that were
/// closed. One that was closed long ago and comes back, because somebody wrote
/// there, looks the same.
fn closed(before: &Look, now: &Look, kind: Kind) -> Vec<Moved> {
    let ended = now.rows.iter().filter_map(|(id, row)| {
        let known = before.rows.get(id);
        let new = if before.closed {
            known.is_none() && before.is_over(row) && !before.is_past_the_end(row)
        } else {
            known.is_some()
        };
        // As `moved` says it when it sees that one go.
        let was = known.unwrap_or(row);
        new.then(|| now.told(kind, was, format!("gone {}", was.stamp)))
    });
    ended.collect()
}

/// One for each repository and kind, so that each observer gets what it chose.
fn events(changed: BTreeSet<Moved>) -> Vec<ItemsChanged> {
    let mut by_place: BTreeMap<(String, String, &str), Vec<Moved>> = BTreeMap::new();
    for one in changed {
        let place = (one.host.clone(), one.scope.clone(), one.kind);
        by_place.entry(place).or_default().push(one);
    }
    let at = moment(Utc::now());
    let all = by_place.into_iter().map(|((host, scope, _), changed)| {
        let parts = changed
            .iter()
            .flat_map(|m| [m.id.as_str(), m.stamp.as_str()]);
        let parts: Vec<&str> = parts.collect();
        let mut items: Vec<String> = changed.iter().map(|m| m.id.clone()).collect();
        items.dedup();
        ItemsChanged {
            event_id: format!("service:{}", digest(&parts)),
            at: at.clone(),
            items,
            places: At::all(&host, &scope),
            by: By::Service,
        }
    });
    all.collect()
}

#[cfg(test)]
#[path = "looks_tests.rs"]
mod tests;
