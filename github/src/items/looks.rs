//! What the lists that something observes look like at GitHub, one look after
//! another, and what changed in between.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use iii_sdk::errors::Error;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::ask::Ask;
use super::format::{Kind, id_of};
use super::me::{Host, hosts};
use super::names;
use super::on_change::{At, By, ItemsChanged, LEAST, OnChangeArgs};
use super::problems::moment;
use super::rows::stamp;
use super::search::{ListRequest, PLACES, Place, StateFilter};
use crate::config::Config;
use crate::reads::facts::{some, text};
use crate::reads::gh::{Repo, failure};
use crate::reads::kept::Order;
use crate::reads::who::digest;
use crate::reads::{item, limit};
use crate::repo::is_name;

/// One question: what is open of a kind, in these repositories of a host, or
/// what concerns the account. Or `closed`: what was closed there last.
#[derive(Clone)]
struct Question {
    host: Host,
    kind: Kind,
    repos: Vec<Repo>,
    closed: bool,
}

/// As few questions as cover what is observed.
fn questions(hosts: &[Host], args: &[OnChangeArgs]) -> Vec<Question> {
    let mut all = Vec::new();
    for host in hosts {
        for kind in [Kind::PullRequest, Kind::Issue] {
            let of_kind = |a: &&OnChangeArgs| a.kinds.as_ref().is_none_or(|k| k.contains(&kind));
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
            };
            all.extend(repos.chunks(PLACES).map(|repos| one(repos.to_vec())));
            if wanted.iter().any(|a| a.places.is_none()) {
                all.push(one(Vec::new()));
            }
        }
    }
    all
}

/// The first page of an answer. Of what is open it is the question a list asks:
/// whichever of the two asks first, the other has the answer.
struct Look {
    host: String,
    closed: bool,
    asked: Order,
    /// The repositories it was over, by each name that is known, in lower case.
    /// Nothing when it was over what concerns the account.
    scopes: BTreeSet<String>,
    /// By GitHub's id.
    rows: HashMap<String, Row>,
    /// There are others after these.
    more: bool,
    /// How long until looking again makes sense: until a list has asked again,
    /// or twice as long when no list shares the question.
    wait: Duration,
}

struct Row {
    scope: String,
    number: u64,
    updated: String,
    stamp: String,
}

async fn look(cfg: &Config, q: &Question) -> Result<Look, Error> {
    let mut request = ListRequest::plain(q.kind);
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
    };
    let before = Order::next();
    let (me, got) = ask.read(cfg).await?;
    if let Some(why) = &got.late {
        return Err(failure("github_error", why.message.clone()));
    }
    let nodes = got.value.streams.iter().flat_map(|s| &s.edges);
    let rows = nodes.filter_map(|(_, node)| {
        let row = Row {
            scope: some(&node["repository"]["nameWithOwner"])?,
            number: node["number"].as_u64()?,
            updated: text(&node["updatedAt"]),
            stamp: stamp(node),
        };
        Some((some(&node["id"])?, row))
    });
    let twice = if got.asked > before {
        got.value.stands
    } else {
        Duration::ZERO
    };
    let now = names::now(&me.host, &q.repos);
    let scopes = now.iter().chain(&q.repos);
    let scopes = scopes.map(|r| format!("{}/{}", r.owner, r.name));
    Ok(Look {
        host: me.host.clone(),
        closed: q.closed,
        asked: got.asked,
        scopes: scopes.map(|name| name.to_ascii_lowercase()).collect(),
        rows: rows.collect(),
        more: got.value.streams.iter().any(|s| s.more),
        wait: got.value.left(&got) + twice,
    })
}

impl Look {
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
        let found = look(cfg, self).await;
        // What is closed now can have been open before.
        let before = earlier.iter().filter(|known| known.about == about);
        let before = before.filter(|known| self.closed || !known.closed);
        let mut once: Vec<Arc<Look>> = Vec::new();
        for look in before.flat_map(|known| known.looks.clone()) {
            if !once.iter().any(|known| Arc::ptr_eq(known, &look)) {
                once.push(look);
            }
        }
        let (looks, wait) = match found {
            Ok(look) => {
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
                (once, wait)
            }
            Err(e) => {
                tracing::debug!(error = %e, "a look for the lists on screen failed");
                (once, limit::pause(cfg, self.host.told.as_deref()))
            }
        };
        Known {
            key,
            about,
            closed: self.closed,
            looks,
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
    ) -> Vec<Known> {
        let mut changed = BTreeSet::new();
        let open = self.stands(&cfg, &earlier, false, &mut changed).await;
        let has_more = |known: &Known| known.looks.iter().any(|look| look.more);
        let about = self.about();
        let same = earlier.iter().filter(|known| known.about == about);
        let same: Vec<&Known> = same.collect();
        let more = has_more(&open);
        // All of them fit now: once more, for what was closed until then.
        let last = !more && same.iter().any(|k| !k.closed && has_more(k));
        // When that failed, open ones still wait to be compared with it.
        let mut closed = same.iter().filter(|k| k.closed);
        let waits = closed.any(|k| k.looks.iter().any(|look| !look.closed));
        let mut all = vec![open];
        if more || last || waits {
            let closed = Self {
                closed: true,
                ..self
            };
            let closed = closed.stands(&cfg, &earlier, last, &mut changed);
            all.push(closed.await);
        }
        for event in events(changed) {
            // Nobody hears it when the worker ends.
            let _ = told.send(event);
        }
        all
    }
}

/// What was observed at the last look.
#[derive(Default)]
pub(super) struct Looks {
    known: Vec<Known>,
}

impl Looks {
    /// Looks at everything that is observed and due, tells what changed since
    /// the last time, and says how long to wait for the next.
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
    ) -> Duration {
        let (mut hosts, unnamed) = hosts(cfg).await;
        let earlier = Arc::new(std::mem::take(&mut self.known));
        let mut most = LEAST;
        if unnamed.is_some() {
            // Without the name of gh's own host nobody knows what is on it. What
            // is known of it stays until it answers.
            let own = Host::unnamed().source();
            hosts.retain(|host| host.source() != own);
            most = limit::pause(cfg, None);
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
            asking.spawn(q.answer(cfg.clone(), earlier.clone(), told.clone()));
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
struct Moved {
    host: String,
    scope: String,
    kind: &'static str,
    id: String,
    stamp: String,
}

/// What `now` has that the looks before it had otherwise. One that a list kept
/// can be older than what is known: then it brings nothing.
fn news(before: &[Arc<Look>], now: &Look, kind: Kind) -> Vec<Moved> {
    let older = before.iter().filter(|before| before.asked < now.asked);
    let changed = older.flat_map(|before| {
        if now.closed {
            closed(before, now)
        } else {
            moved(before, now)
        }
    });
    let changed = changed.map(|(row, stamp)| Moved {
        host: now.host.clone(),
        scope: row.scope.clone(),
        kind: kind.name(),
        id: id_of(kind, &now.host, &row.scope, row.number),
        stamp,
    });
    changed.collect()
}

/// What is new, what is no longer open, and what was updated, of the
/// repositories that both looks were over. Not what only left the page, or came
/// into it, because something else did.
fn moved<'a>(before: &'a Look, now: &'a Look) -> Vec<(&'a Row, String)> {
    let came = now.rows.iter().filter(|(id, row)| {
        let known = before.rows.get(*id);
        known.map_or_else(
            || before.is_over(row) && !before.is_past_the_end(row),
            |known| known.stamp != row.stamp,
        )
    });
    let went = before.rows.iter().filter(|(id, row)| {
        !now.rows.contains_key(*id) && now.is_over(row) && !now.is_past_the_end(row)
    });
    let went = went.map(|(_, row)| (row, format!("gone {}", row.stamp)));
    let came = came.map(|(_, row)| (row, row.stamp.clone()));
    came.chain(went).collect()
}

/// What is closed `now`, and was open `before` or not among the last that were
/// closed. One that was closed long ago and comes back, because somebody wrote
/// there, looks the same.
fn closed<'a>(before: &'a Look, now: &'a Look) -> Vec<(&'a Row, String)> {
    let ended = now.rows.iter().filter_map(|(id, row)| {
        let known = before.rows.get(id);
        let new = if before.closed {
            known.is_none() && before.is_over(row) && !before.is_past_the_end(row)
        } else {
            known.is_some()
        };
        // As `moved` says it when it sees that one go.
        let was = known.unwrap_or(row);
        new.then(|| (was, format!("gone {}", was.stamp)))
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
