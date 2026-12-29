//! What one account is asked for a page of a list, and what it answered: one
//! request for the plain fields of its rows ([`super::rows`]).

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::Utc;
use iii_sdk::errors::Error;
use serde_json::{Map, Value, json};

use super::format::Kind;
use super::me::{self, Host, Me};
use super::merge::Stream;
use super::names;
use super::rows::{FIELDS, rollup_of};
use super::search::{ListRequest, Place, Search};
use crate::config::Config;
use crate::reads::facts::{some, text, with_fragments};
use crate::reads::gh::{self, Rate, graphql};
use crate::reads::kept::{Got, Kept, Order};
use crate::reads::limit;
use crate::reads::who::{self, answered};

/// What a page of one source was read as.
#[derive(Debug)]
pub(super) struct Index {
    login: String,
    pub streams: Vec<Stream>,
    /// What GitHub calls each repository that was asked for by name.
    places: Vec<Option<String>>,
    /// The rows that were asked for by id, in that order.
    pub rest: Vec<Value>,
    pub problems: Vec<(Option<usize>, gh::Problem)>,
    pub stands: Duration,
}

impl Index {
    /// How long this answer still stands.
    pub fn left(&self, got: &Got<Self>) -> Duration {
        let age = (Utc::now() - got.read_at).to_std().unwrap_or_default();
        self.stands.saturating_sub(age)
    }
}

static KEPT: LazyLock<Kept<Index>> = LazyLock::new(Kept::new);

/// Lists that were asked for before this are read again.
pub(super) fn forget(before: Order) {
    KEPT.forget_before(before);
}

/// What one source is asked.
pub(super) struct Ask {
    pub request: ListRequest,
    pub host: Host,
    pub repos: Vec<gh::Repo>,
    pub searches: Vec<Search>,
    pub places: Vec<Place>,
    /// Beside them these rows, by GitHub's id. A page asks for none.
    pub rest: Vec<String>,
}

/// One request for so many searches, and for whether so many repositories are
/// there: a search leaves out the ones it cannot see without a word. `rest`: and
/// for rows by their ids.
pub(crate) fn query(kind: Kind, searches: usize, places: usize, host: &str, rest: bool) -> String {
    let (row, on) = match kind {
        Kind::PullRequest => ("PullRow", "PullRequest"),
        Kind::Issue => ("IssueRow", "Issue"),
    };
    let rollup = match kind {
        Kind::PullRequest => format!(" ... on {on} {{ {} }}", rollup_of(host)),
        Kind::Issue => String::new(),
    };
    let mut vars = vec!["$first: Int!".to_string()];
    let mut fields = String::new();
    for i in 0..searches {
        vars.push(format!("$s{i}: String!, $a{i}: String"));
        fields.push_str(&format!(
            "  s{i}: search(query: $s{i}, type: ISSUE, first: $first, after: $a{i}) {{ issueCount pageInfo {{ hasNextPage }} edges {{ cursor node {{ ...{row}{rollup} }} }} }}\n"
        ));
    }
    for i in 0..places {
        vars.push(format!("$o{i}: String!, $n{i}: String!"));
        fields.push_str(&format!(
            "  r{i}: repository(owner: $o{i}, name: $n{i}) {{ nameWithOwner }}\n"
        ));
    }
    if rest {
        vars.push("$ids: [ID!]!".into());
        fields.push_str(&format!("  nodes(ids: $ids) {{ id ...{row}{rollup} }}\n"));
    }
    with_fragments(
        format!(
            "query({}) {{\n  viewer {{ login }}\n  rateLimit {{ cost limit remaining resetAt }}\n{fields}}}",
            vars.join(", ")
        ),
        FIELDS,
    )
}

impl Ask {
    /// The searches that are not at their end.
    fn open(&self) -> impl Iterator<Item = (usize, &Place)> {
        let all = self.places.iter().enumerate();
        all.filter(|(_, place)| **place != Place::End)
    }

    fn variables(&self, searches: &[Search], repos: &[gh::Repo]) -> Value {
        let mut vars = Map::new();
        vars.insert("first".into(), json!(self.request.limit()));
        for (i, (n, place)) in self.open().enumerate() {
            let after = match place {
                Place::After(cursor) => Some(cursor),
                Place::Start | Place::End => None,
            };
            vars.insert(format!("s{i}"), json!(searches[n].words));
            vars.insert(format!("a{i}"), json!(after));
        }
        for (i, repo) in repos.iter().enumerate() {
            vars.insert(format!("o{i}"), json!(repo.owner));
            vars.insert(format!("n{i}"), json!(repo.name));
        }
        if !self.rest.is_empty() {
            vars.insert("ids".into(), json!(self.rest));
        }
        Value::Object(vars)
    }

    /// What its answer is kept under. GitHub takes a name in any letter case.
    pub fn question(&self) -> Result<Value, Error> {
        let repos: Vec<gh::Repo> = self.repos.iter().map(gh::Repo::lower).collect();
        let searches = self.request.searches(&repos)?;
        Ok(json!([
            self.request.kind,
            self.variables(&searches, &repos)
        ]))
    }

    fn index(&self, answer: &gh::Answer) -> Index {
        let data = &answer.data;
        let mut streams: Vec<Stream> = self.searches.iter().map(|_| Stream::default()).collect();
        for (i, (n, _)) in self.open().enumerate() {
            streams[n] = Stream::read(&data[format!("s{i}")]);
        }
        let places = (0..self.repos.len())
            .map(|i| some(&data[format!("r{i}")]["nameWithOwner"]))
            .collect();
        let missing = answer.missing.iter().cloned();
        let missing = missing.map(|(n, problem)| (Some(n), problem));
        // A part of what was found, not of a repository asked for by name.
        let problems = answer.problems.iter().cloned();
        let rate = Rate::read(data);
        Index {
            login: text(&data["viewer"]["login"]),
            streams,
            places,
            rest: data["nodes"].as_array().cloned().unwrap_or_default(),
            problems: missing.chain(problems.map(|p| (None, p))).collect(),
            stands: Duration::from_millis(Rate::list_refresh_ms(rate.as_ref(), Utc::now())),
        }
    }

    async fn ask(&self, cfg: &Config, me: &Me) -> Result<Index, Error> {
        let host = self.host.told.as_deref();
        let searches = self.request.searches(&names::now(&me.host, &self.repos))?;
        let vars = self.variables(&searches, &self.repos);
        let open = self.open().count();
        let query = query(
            self.request.kind,
            open,
            self.repos.len(),
            &me.host,
            !self.rest.is_empty(),
        );
        let answer = graphql(cfg, host, &query, vars).await;
        Ok(self.index(&limit::noted(cfg, host, answer).await?))
    }

    pub async fn read(&self, cfg: &Config) -> Result<(Arc<Me>, Got<Index>), Error> {
        let host = self.host.told.as_deref();
        let (of, fresh) = (self.question()?, self.request.fresh == Some(true));
        for _ in 0..2 {
            let me = self.host.me(cfg).await?;
            let got = answered(&KEPT, cfg, host, &of, fresh, || async {
                // It may be the second try, after gh signed in as somebody else.
                let who = &self.host.me(cfg).await?;
                limit::spare(cfg, host, &who.key)?;
                let mut index = self.ask(cfg, who).await?;
                if names::learn(&who.host, &self.repos, &index.places) {
                    index = self.ask(cfg, who).await?;
                }
                let stands = index.stands;
                Ok((index, stands))
            })
            .await?;
            if me::owns(cfg, host, &me, &got.value.login, got.asked).await? {
                return Ok((me, got));
            }
            // They have another name on GitHub now, or gh another login.
            me::forget(&me);
        }
        Err(who::changed())
    }

    pub fn has(&self, index: &Index, node: &Value) -> bool {
        let scope = node["repository"]["nameWithOwner"].as_str();
        let is = |name: &str| scope.is_some_and(|scope| scope.eq_ignore_ascii_case(name));
        // A `repo:` in somebody's search would bring rows of another one.
        self.repos.is_empty()
            || self
                .repos
                .iter()
                .any(|r| is(&format!("{}/{}", r.owner, r.name)))
            || index.places.iter().flatten().any(|name| is(name))
    }
}
