//! The people, labels and milestones that the lists read so far had in them:
//! the likely ones to filter by, and all there is without asking GitHub.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use super::choices::{ChoiceOf, Named, Names};
use super::format::Item;
use super::me::{Me, hosts};
use crate::config::Config;
use crate::reads::gh::Repo;
use crate::reads::who;

/// A label can be gone by then, and an access too.
const OLD: Duration = Duration::from_secs(60 * 60);

/// What the lists had in them, of one repository.
struct Seen {
    since: Instant,
    people: Vec<Named>,
    labels: Vec<Named>,
    milestones: Vec<Named>,
}

/// By account and repository.
type Repos = BTreeMap<(String, String), Seen>;
static SEEN: Mutex<Repos> = Mutex::new(BTreeMap::new());
/// Repositories remembered at once, and names of each.
const REPOS: usize = 500;
const NAMES: usize = 200;

fn seen() -> MutexGuard<'static, Repos> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn note(all: &mut Vec<Named>, name: Named) {
    let room = all.len() < NAMES;
    match all.iter_mut().find(|known| known.id == name.id) {
        // It can have another colour by now.
        Some(known) => *known = name,
        None if room => all.push(name),
        None => {}
    }
}

/// Takes in the names of a row that a list just read.
pub(super) fn saw(me: &Me, item: &Item) {
    let mut seen = seen();
    let key = (me.key.clone(), item.scope.to_lowercase());
    if seen.len() >= REPOS && !seen.contains_key(&key) {
        seen.clear();
    }
    let its = seen.entry(key).or_insert_with(Seen::new);
    if its.since.elapsed() >= OLD {
        *its = Seen::new();
    }
    let people = item.author.iter().chain(item.assignees.iter().flatten());
    for who in people.filter(|who| who.id != "ghost") {
        note(&mut its.people, Named::somebody(who.clone()));
    }
    for label in item.labels.iter().flatten() {
        let named = Named {
            color: label.color.clone(),
            ..Named::plain(label.name.clone())
        };
        note(&mut its.labels, named);
    }
    let fields = item.fields.iter().flatten();
    for milestone in fields.filter(|field| field.name == "milestone") {
        note(&mut its.milestones, Named::plain(milestone.value.clone()));
    }
}

impl Seen {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            people: Vec::new(),
            labels: Vec::new(),
            milestones: Vec::new(),
        }
    }

    /// An app writes, and is neither assigned nor asked here.
    fn of(&self, field: ChoiceOf) -> impl Iterator<Item = &Named> {
        let all = match field {
            ChoiceOf::Label => &self.labels,
            ChoiceOf::Milestone => &self.milestones,
            _ => &self.people,
        };
        let new = self.since.elapsed() < OLD;
        let apps = !matches!(field, ChoiceOf::Assignee | ChoiceOf::Reviewer);
        all.iter()
            .filter(move |name| new && (apps || !name.id.starts_with("app/")))
    }
}

/// The account can't see it any more, or not now: neither the names that it had.
pub(super) fn forget(me: &Me, repo: &Repo) {
    seen().remove(&(me.key.clone(), scope(repo)));
}

fn scope(repo: &Repo) -> String {
    format!("{}/{}", repo.owner, repo.name).to_lowercase()
}

/// What the lists of this account had in them of these repositories.
pub(super) fn in_lists(me: &Me, repos: &[Repo], field: ChoiceOf, search: &str) -> Vec<Named> {
    let seen = seen();
    let mut names = Names::default();
    for repo in repos {
        if let Some(its) = seen.get(&(me.key.clone(), scope(repo))) {
            names.add(its.of(field).filter(|name| name.has(search)));
        }
    }
    names.all
}

/// What the lists of the accounts that are signed in now had in them.
pub(super) async fn everywhere(cfg: &Config, field: ChoiceOf, search: &str) -> Names {
    let mut keys = Vec::new();
    for host in hosts(cfg).await.0 {
        let account = who::account(cfg, host.told.as_deref()).await;
        keys.extend(account.ok().map(|account| account.key));
    }
    let mut names = Names::default();
    for ((key, _), its) in seen().iter() {
        if keys.contains(key) {
            names.add(its.of(field).filter(|name| name.has(search)));
        }
    }
    names.in_order();
    names
}
