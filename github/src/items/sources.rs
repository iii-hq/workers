//! `github::items::sources`: which accounts there are, and what a list of one
//! can be asked for.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::format::{Kind, Problem, ProblemCode};
use super::me::{Host, guess, hosts, learn, me};
use super::problems::invalid;
use super::search::ListRequest;
use crate::config::Config;
use crate::reads::gh::Repo;
use crate::reads::who;

pub const SOURCES_ID: &str = "github::items::sources";
pub const SOURCES_DESC: &str = "Read-only. The GitHub accounts whose pull requests and issues github::items::list can list, one for each host, with the filters and orders it takes. One that cannot be read is there with its `problem`, such as not_signed_in with where to sign in. `watches`: an item and a list need no timer while github::items::on-change is observed.";

/// The names of [`Filters`](super::search::Filters).
const FILTERS: [&str; 8] = [
    "author",
    "assignee",
    "reviewer",
    "labels",
    "not_labels",
    "draft",
    "review",
    "checks",
];

/// Takes nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SourcesRequest {}

/// `github::items::sources` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SourcesResponse {
    pub sources: Vec<Source>,
    /// What this worker looks at by itself while github::items::on-change is
    /// observed: a page needs no timer for it.
    pub watches: Vec<Watched>,
}

/// What a page has on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Watched {
    /// Those that its observer names in `ids`.
    Item,
    /// Of the `places` that its observer names, or of what concerns the account.
    List,
}

/// An account on a host.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Source {
    /// Opaque, and the same after a restart.
    pub id: String,
    /// `github`.
    pub provider: String,
    /// What people call it.
    pub name: String,
    pub host: String,
    /// The login; missing while it is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The `id` of this account where it is somebody: in `author`, `assignees`
    /// and `who`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub me: Option<String>,
    pub kinds: Vec<Kind>,
    /// What `state` can be. `merged` is only for pull requests.
    pub states: Vec<String>,
    /// The filters it can apply. `reviewer`, `draft`, `review` and `checks` are
    /// only for pull requests.
    pub filters: Vec<String>,
    pub sorts: Vec<String>,
    /// github::items::reports reads what is attached to its pull requests, and
    /// says for each whether GitHub has that there.
    pub reports: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

fn names<const N: usize>(all: [&str; N]) -> Vec<String> {
    all.map(str::to_string).to_vec()
}

pub(crate) async fn sources(cfg: &Config) -> Result<SourcesResponse, Error> {
    let mut sources = Vec::new();
    for host in hosts(cfg).await.0 {
        let me = me(cfg, host.told.as_deref()).await;
        let asked = host.asked(me.as_ref().ok().map(|me| &**me));
        sources.push(Source {
            id: asked.source.clone(),
            provider: "github".into(),
            name: if asked.name == "github.com" {
                "GitHub".into()
            } else {
                asked.name.clone()
            },
            host: asked.name.clone(),
            account: asked.account.clone(),
            me: asked.account.clone(),
            kinds: vec![Kind::PullRequest, Kind::Issue],
            states: names(["open", "closed", "merged", "all"]),
            filters: names(FILTERS),
            sorts: names(["updated", "created", "oldest"]),
            reports: true,
            problem: me.err().map(|e| Problem::of(cfg, &asked, &e, None)),
        });
    }
    Ok(SourcesResponse {
        sources,
        watches: vec![Watched::Item, Watched::List],
    })
}

/// Which sources are asked.
#[derive(Default)]
pub(super) struct Chosen {
    /// Each with its repositories.
    pub sources: Vec<(Host, Vec<Repo>)>,
    /// Hosts that have places in this and don't answer.
    pub problems: Vec<Problem>,
    /// Places that are on no host to ask. They don't take the others with them.
    pub nowhere: Vec<Problem>,
    /// A host didn't say what it is called: the same request can have another
    /// source as soon as it does.
    pub unsure: bool,
}

const NOWHERE: &str = "This place is on none of the hosts that were asked. For one on another host, a person lists that host in allowed_hosts of the github configuration.";

/// Where a place is.
enum Home {
    /// On this one of the hosts.
    At(usize),
    /// On a host that doesn't answer, or it can be: what is wrong there.
    Silent(Problem),
    Nowhere,
}

/// The hosts, and what they said of themselves.
struct Hosts<'a> {
    cfg: &'a Config,
    all: Vec<Host>,
    /// What kept gh's own from saying its name.
    unnamed: Option<Error>,
    /// The others were asked for theirs, and this one didn't answer.
    learned: Option<Option<(Host, Error)>>,
}

impl Hosts<'_> {
    fn called(&self, name: &str) -> Option<usize> {
        // One that is listed by this name comes before one that only says it.
        let told = |host: &Host| host.told.as_ref().is_some_and(|told| told == name);
        let own = self
            .all
            .iter()
            .position(|h| h.told.is_none() && h.is_called(name));
        let told = || self.all.iter().position(told);
        own.or_else(told)
            .or_else(|| self.all.iter().position(|host| host.is_called(name)))
    }

    /// What is wrong with gh's own host. `place`: it may be there, and nobody
    /// can say.
    fn own(&self, why: &Error, place: Option<&str>) -> Home {
        let asked = Host::unnamed().asked(None);
        Home::Silent(Problem::of(self.cfg, &asked, why, place))
    }

    /// Nobody is told the place, and only a host that is connected is asked
    /// what it is called.
    async fn home(&mut self, place: &Repo) -> Home {
        let Some(name) = place.host.as_ref().map(|name| name.to_ascii_lowercase()) else {
            return match &self.unnamed {
                Some(why) => self.own(why, None),
                None => Home::At(0),
            };
        };
        let (guess, certain) = guess();
        let guessed = guess.eq_ignore_ascii_case(&name);
        if let Some(why) = self.unnamed.as_ref().filter(|_| guessed && certain) {
            return self.own(why, None);
        }
        if let Some(n) = self.called(&name) {
            return Home::At(n);
        }
        if let Some(why) = self.unnamed.as_ref().filter(|_| guessed) {
            return self.own(why, None);
        }
        if self.learned.is_none() {
            self.learned = Some(learn(self.cfg, &mut self.all).await);
            if let Some(n) = self.called(&name) {
                return Home::At(n);
            }
        }
        let place = place.full();
        match (
            &self.unnamed,
            self.learned.as_ref().and_then(Option::as_ref),
        ) {
            (Some(why), _) => self.own(why, Some(&place)),
            (None, Some((host, why))) => {
                let asked = host.asked(None);
                Home::Silent(Problem::of(self.cfg, &asked, why, Some(&place)))
            }
            (None, None) => Home::Nowhere,
        }
    }
}

/// It fails only for a wrong question: a source that there isn't, or places of
/// which none is on a host to ask.
pub(super) async fn chosen(cfg: &Config, r: &ListRequest) -> Result<Chosen, Error> {
    let places: Vec<Repo> = r.places.iter().flatten().map(Repo::of_place).collect();
    if places.iter().any(|place| place.host.is_some()) {
        // Whether that is gh's own host is up to who gh is now, not to who it
        // was a moment ago. If it can't be said, `hosts` says why.
        let _ = who::account_now(cfg, None).await;
    }
    let (all, unnamed) = hosts(cfg).await;
    let ids: Vec<String> = all.iter().map(Host::source).collect();
    let wanted = r.sources.as_ref();
    if wanted.is_some_and(|wanted| wanted.iter().any(|id| !ids.contains(id))) {
        return Err(invalid(
            "One of `sources` is none here: github::items::sources names them.",
        ));
    }
    let wants = |source: &String| wanted.is_none_or(|wanted| wanted.contains(source));
    let is_wanted = |n: usize| wants(&ids[n]);
    if places.is_empty() {
        let all = all.into_iter().enumerate().filter(|(n, _)| is_wanted(*n));
        return Ok(Chosen {
            sources: all.map(|(_, host)| (host, Vec::new())).collect(),
            ..Chosen::default()
        });
    }
    let mut asked = (0..ids.len()).filter(|n| is_wanted(*n));
    let only = asked.next().filter(|_| asked.next().is_none());
    let mut hosts = Hosts {
        cfg,
        all,
        unnamed,
        learned: None,
    };
    let mut repos: Vec<Vec<Repo>> = vec![Vec::new(); ids.len()];
    let mut chosen = Chosen::default();
    for mut place in places {
        let home = match only {
            // Without a host it is on the only one that is asked.
            Some(n) if n > 0 && place.host.is_none() => Home::At(n),
            _ => hosts.home(&place).await,
        };
        match home {
            Home::At(n) if is_wanted(n) => {
                // gh knows its own host, and isn't told it.
                if hosts.all[n].told.is_none() {
                    place.host = None;
                }
                if !repos[n].iter().any(|r| by_name(r) == by_name(&place)) {
                    repos[n].push(place);
                }
            }
            Home::Silent(problem) if problem.source.as_ref().is_some_and(wants) => {
                // Once for a host, however many places are on it.
                if !chosen.problems.contains(&problem) {
                    chosen.problems.push(problem);
                }
            }
            _ => chosen.nowhere.push(Problem {
                place: Some(place.full()),
                ..Problem::plain(ProblemCode::Invalid, NOWHERE.into())
            }),
        }
    }
    let learned = hosts.learned.as_ref().and_then(Option::as_ref);
    chosen.unsure = hosts.unnamed.is_some() || learned.is_some();
    let sources = hosts.all.into_iter().zip(repos);
    chosen.sources = sources.filter(|(_, repos)| !repos.is_empty()).collect();
    if chosen.sources.is_empty() && chosen.problems.is_empty() {
        return Err(invalid(NOWHERE));
    }
    // The same question however a page puts them.
    chosen
        .sources
        .iter_mut()
        .for_each(|(_, repos)| in_order(repos));
    Ok(chosen)
}

fn in_order(repos: &mut [Repo]) {
    repos.sort_by_cached_key(by_name);
}

/// On one host, which can have two names itself.
fn by_name(repo: &Repo) -> String {
    format!("{}/{}", repo.owner, repo.name).to_ascii_lowercase()
}
