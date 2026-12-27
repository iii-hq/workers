//! What a list is asked for, in the words of GitHub's search.
//!
//! One search reads a hundred repositories at once: several `repo:` are any of
//! them. What is said twice otherwise, such as two labels, has to hold twice.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::format::{Kind, ReviewState};
use super::problems::invalid;
use crate::reads::gh;
use crate::reads::who::digest;
use crate::repo::{self, is_name};

/// Repositories in one search.
pub(super) const PLACES: usize = 100;
/// GitHub refuses more than 256 characters beside the qualifiers.
const SEARCH_CHARS: usize = 200;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListRequest {
    pub kind: Kind,
    /// Only these sources, by the `id` of github::items::sources. Omitted:
    /// all of them.
    pub sources: Option<Vec<String>>,
    /// Only these repositories, "owner/name" or "host/owner/name", 100 at most.
    /// One without a host is on gh's own, or on that of the one source.
    /// Without `places` and `mine` it is what concerns the account: `mine: any`.
    pub places: Option<Vec<repo::Place>>,
    /// What concerns the signed-in account.
    pub mine: Option<Mine>,
    /// `open` when omitted, with the drafts.
    pub state: Option<StateFilter>,
    pub filters: Option<Filters>,
    /// Words, a number (`482` or `#482`), or GitHub's own qualifiers.
    pub search: Option<String>,
    /// GitHub has no saved views to choose from.
    pub view: Option<String>,
    /// `updated` when omitted.
    pub sort: Option<Sort>,
    /// The `next` of the page before, with the rest of the request unchanged.
    pub cursor: Option<String>,
    /// 50 when omitted, 100 at most.
    pub limit: Option<usize>,
    /// Ask GitHub now, for a person who wants it. Not while less than a tenth
    /// of the hour's points is left.
    pub fresh: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mine {
    /// Written by it.
    Author,
    /// Its review is asked for. Only of pull requests.
    Review,
    /// Assigned to it.
    Assignee,
    /// Any of the three.
    Any,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateFilter {
    #[default]
    Open,
    /// Closed without being merged.
    Closed,
    /// Only of pull requests.
    Merged,
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// The last updated first.
    #[default]
    Updated,
    /// The newest first.
    Created,
    /// The oldest first.
    Oldest,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct Filters {
    /// The `id` of a person.
    pub author: Option<String>,
    pub assignee: Option<String>,
    /// Whose review is asked for. Only of pull requests.
    pub reviewer: Option<String>,
    /// All of them.
    pub labels: Option<Vec<String>>,
    /// None of them.
    pub not_labels: Option<Vec<String>>,
    /// Only of pull requests, as the rest.
    pub draft: Option<bool>,
    pub review: Option<ReviewState>,
    pub checks: Option<ChecksFilter>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChecksFilter {
    Passed,
    Failed,
    Running,
}

/// One search, and whether what it finds waits for this account's review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Search {
    pub words: String,
    pub wants_me: bool,
}

fn quoted(label: &str) -> Result<String, Error> {
    if label.is_empty() || label.contains(['"', '\\', '\n', '\r']) {
        return Err(invalid(
            "A label to filter by cannot be empty or have a quotation mark in it.",
        ));
    }
    Ok(format!("\"{label}\""))
}

/// Somebody, as the search takes them: a login, `@me`, or `app/name`.
fn person(id: &str) -> Result<&str, Error> {
    let known = id == "@me" || is_name(id.strip_prefix("app/").unwrap_or(id));
    known
        .then_some(id)
        .ok_or_else(|| invalid("A person to filter by is the `id` of one: a login."))
}

impl ListRequest {
    /// What is open of a kind, as a list asks for it that names nothing else.
    pub(super) fn plain(kind: Kind) -> Self {
        Self {
            kind,
            sources: None,
            places: None,
            mine: None,
            state: None,
            filters: None,
            search: None,
            view: None,
            sort: None,
            cursor: None,
            limit: None,
            fresh: None,
        }
    }

    pub(super) fn limit(&self) -> usize {
        self.limit.unwrap_or(50).clamp(1, 100)
    }

    pub(super) fn sort(&self) -> Sort {
        self.sort.unwrap_or_default()
    }

    /// Whether the words of the caller bring rows from elsewhere than `places`.
    /// Those are left out, and GitHub counts them.
    pub(super) fn reaches_out(&self) -> bool {
        let words = self.search.as_deref().unwrap_or_default();
        let words = words.to_ascii_lowercase();
        let more = ["repo:", "org:", "user:"];
        self.places.iter().flatten().next().is_some() && more.iter().any(|q| words.contains(q))
    }

    /// Everything that was asked for and that GitHub cannot tell.
    pub(super) fn unsupported(&self) -> Vec<String> {
        let mut all = Vec::new();
        let mut cannot = |asked: bool, name: &str| {
            if asked {
                all.push(name.to_string());
            }
        };
        cannot(self.view.is_some(), "view");
        if self.kind == Kind::Issue {
            let filters = self.filters.clone().unwrap_or_default();
            cannot(self.mine == Some(Mine::Review), "mine");
            cannot(self.state == Some(StateFilter::Merged), "state");
            cannot(filters.reviewer.is_some(), "reviewer");
            cannot(filters.draft.is_some(), "draft");
            cannot(filters.review.is_some(), "review");
            cannot(filters.checks.is_some(), "checks");
        }
        all
    }

    /// The searches that bring it from the host where `places` are.
    pub(super) fn searches(&self, places: &[gh::Repo]) -> Result<Vec<Search>, Error> {
        if places.len() > PLACES {
            return Err(invalid(format!(
                "{PLACES} repositories at most, got {}.",
                places.len()
            )));
        }
        let mine = match self.mine {
            None if places.is_empty() => Some(Mine::Any),
            mine => mine,
        };
        let pulls = self.kind == Kind::PullRequest;
        let of_mine: &[(&str, bool)] = match mine {
            None => &[("", false)],
            Some(Mine::Author) => &[(" author:@me", false)],
            Some(Mine::Assignee) => &[(" assignee:@me", false)],
            Some(Mine::Review) => &[(" review-requested:@me", true)],
            Some(Mine::Any) if pulls => &[
                (" author:@me", false),
                (" assignee:@me", false),
                (" review-requested:@me", true),
            ],
            Some(Mine::Any) => &[(" author:@me", false), (" assignee:@me", false)],
        };
        let rest = self.words(places)?;
        Ok(of_mine
            .iter()
            .map(|(whose, wants_me)| Search {
                words: rest.replacen("{mine}", whose, 1),
                wants_me: *wants_me,
            })
            .collect())
    }

    /// The words of the search, with `{mine}` where that goes.
    fn words(&self, places: &[gh::Repo]) -> Result<String, Error> {
        let mut words = match self.kind {
            Kind::PullRequest => "is:pr",
            Kind::Issue => "is:issue",
        }
        .to_string();
        words.push_str(match (self.state.unwrap_or_default(), self.kind) {
            (StateFilter::Open, _) => " is:open",
            (StateFilter::Closed, Kind::PullRequest) => " is:closed is:unmerged",
            (StateFilter::Closed, Kind::Issue) => " is:closed",
            (StateFilter::Merged, _) => " is:merged",
            (StateFilter::All, _) => "",
        });
        words.push_str("{mine}");
        words.push_str(match self.sort() {
            Sort::Updated => " sort:updated-desc",
            Sort::Created => " sort:created-desc",
            Sort::Oldest => " sort:created-asc",
        });
        if places.is_empty() {
            words.push_str(" archived:false");
        }
        let filters = self.filters.clone().unwrap_or_default();
        for (name, who) in [
            ("author", &filters.author),
            ("assignee", &filters.assignee),
            ("review-requested", &filters.reviewer),
        ] {
            if let Some(who) = who {
                words.push_str(&format!(" {name}:{}", person(who)?));
            }
        }
        for (name, labels) in [("label", &filters.labels), ("-label", &filters.not_labels)] {
            for label in labels.iter().flatten() {
                words.push_str(&format!(" {name}:{}", quoted(label)?));
            }
        }
        if let Some(draft) = filters.draft {
            words.push_str(&format!(" draft:{draft}"));
        }
        words.push_str(match filters.review {
            None => "",
            Some(ReviewState::Approved) => " review:approved",
            Some(ReviewState::ChangesRequested) => " review:changes_requested",
            Some(ReviewState::Waiting) => " review:required",
            Some(ReviewState::None) => " review:none",
        });
        words.push_str(match filters.checks {
            None => "",
            Some(ChecksFilter::Passed) => " status:success",
            Some(ChecksFilter::Failed) => " status:failure",
            Some(ChecksFilter::Running) => " status:pending",
        });
        for place in places {
            words.push_str(&format!(" repo:{}/{}", place.owner, place.name));
        }
        if let Some(search) = self.wanted()? {
            words.push(' ');
            words.push_str(&search);
        }
        Ok(words)
    }

    fn wanted(&self) -> Result<Option<String>, Error> {
        let words = self.search.as_deref().unwrap_or_default();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.chars().count() > SEARCH_CHARS {
            return Err(invalid(format!(
                "A search has {SEARCH_CHARS} characters at most."
            )));
        }
        // `#482` finds the number.
        let number = words.strip_prefix('#').filter(|n| {
            let digits = n.bytes().all(|b| b.is_ascii_digit());
            digits && !n.is_empty()
        });
        let words = number.unwrap_or(&words).to_string();
        Ok(Some(words).filter(|words| !words.is_empty()))
    }

    /// What tells this list from another, as it was asked for: a cursor holds
    /// for one of them.
    pub(super) fn question(&self) -> Result<String, Error> {
        let places = self.places.iter().flatten();
        let mut places: Vec<_> = places.map(|p| p.as_str().to_ascii_lowercase()).collect();
        let mut sources = self.sources.clone();
        places.sort_unstable();
        sources.iter_mut().for_each(|ids| ids.sort_unstable());
        let words: Vec<String> = self.searches(&[])?.into_iter().map(|s| s.words).collect();
        let all = json!([self.kind, sources, places, words]);
        Ok(digest(&[&all.to_string()]))
    }
}

/// How far one search was read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Place {
    #[default]
    Start,
    After(String),
    End,
}

/// How far one source was read: each of its searches, in their order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Part {
    source: String,
    /// Which searches these are.
    words: String,
    places: Vec<Place>,
}

impl Part {
    pub fn new(source: String, searches: &[Search], places: Vec<Place>) -> Self {
        let words: Vec<&str> = searches.iter().map(|s| s.words.as_str()).collect();
        Self {
            source,
            words: digest(&words),
            places,
        }
    }
}

/// How far a list was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Cursor {
    question: String,
    parts: Vec<Part>,
}

impl Cursor {
    /// Nothing when every search is at its end.
    pub fn next(question: &str, parts: Vec<Part>) -> Option<String> {
        let mut places = parts.iter().flat_map(|part| &part.places);
        if places.all(|place| *place == Place::End) {
            return None;
        }
        let cursor = Self {
            question: question.to_string(),
            parts,
        };
        Some(URL_SAFE_NO_PAD.encode(json!(cursor).to_string()))
    }

    /// The places of `cursor` in these searches, when it is one of this
    /// question; and its parts of a source that isn't there now. One that it
    /// doesn't have didn't answer before, and starts here.
    pub fn read(
        cursor: Option<&str>,
        question: &str,
        searches: &[(String, Vec<Search>)],
    ) -> Result<(Vec<Vec<Place>>, Vec<Part>), Error> {
        let read = match cursor {
            None => Some(Vec::new()),
            Some(cursor) => {
                let read = URL_SAFE_NO_PAD.decode(cursor).ok();
                let read = read.and_then(|text| serde_json::from_slice::<Self>(&text).ok());
                read.filter(|read| read.question == question)
                    .map(|read| read.parts)
            }
        };
        let start = |(source, all): &(String, Vec<Search>)| {
            Part::new(source.clone(), all, vec![Place::Start; all.len()])
        };
        let mut parts = read.ok_or_else(another)?;
        let mut places = Vec::new();
        for now in searches.iter().map(start) {
            let known = parts.iter().position(|part| part.source == now.source);
            let part = known.map_or_else(|| now.clone(), |n| parts.remove(n));
            if part.words != now.words || part.places.len() != now.places.len() {
                return Err(another());
            }
            places.push(part.places);
        }
        Ok((places, parts))
    }
}

fn another() -> Error {
    invalid("The cursor is not the `next` of this list. Start again without it.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn asked(request: Value) -> ListRequest {
        serde_json::from_value(request).unwrap()
    }

    fn is_invalid<T: std::fmt::Debug>(refused: Result<T, Error>) -> bool {
        matches!(refused.unwrap_err(), Error::Remote { code, .. } if code == "invalid")
    }

    fn words(request: Value) -> Vec<String> {
        let request = asked(request);
        let places: Vec<gh::Repo> = request
            .places
            .iter()
            .flatten()
            .map(gh::Repo::of_place)
            .collect();
        let all = request.searches(&places).unwrap();
        all.into_iter().map(|s| s.words).collect()
    }

    #[test]
    fn a_hundred_repositories_are_one_search() {
        let places: Vec<String> = (0..100).map(|n| format!("acme/r{n}")).collect();
        let all = words(json!({ "kind": "pull_request", "places": places }));
        assert_eq!(all.len(), 1);
        assert!(all[0].starts_with("is:pr is:open sort:updated-desc repo:acme/r0 repo:acme/r1"));
        let more: Vec<String> = (0..101).map(|n| format!("acme/r{n}")).collect();
        let request = asked(json!({ "kind": "pull_request", "places": more }));
        let places: Vec<gh::Repo> = request
            .places
            .iter()
            .flatten()
            .map(gh::Repo::of_place)
            .collect();
        assert!(is_invalid(request.searches(&places)));
    }

    #[test]
    fn what_is_mine_is_three_searches_and_of_issues_two() {
        assert_eq!(
            words(json!({ "kind": "pull_request" })),
            [
                "is:pr is:open author:@me sort:updated-desc archived:false",
                "is:pr is:open assignee:@me sort:updated-desc archived:false",
                "is:pr is:open review-requested:@me sort:updated-desc archived:false",
            ]
        );
        assert_eq!(words(json!({ "kind": "issue", "mine": "any" })).len(), 2);
        let one = json!({ "kind": "pull_request", "mine": "author", "places": ["acme/shop"] });
        assert_eq!(
            words(one),
            ["is:pr is:open author:@me sort:updated-desc repo:acme/shop"]
        );
    }

    #[test]
    fn closed_and_merged_are_two_things() {
        let of = |kind: &str, state: &str| {
            let request = json!({ "kind": kind, "state": state, "places": ["acme/shop"] });
            words(request).remove(0)
        };
        assert!(of("pull_request", "closed").starts_with("is:pr is:closed is:unmerged sort"));
        assert!(of("pull_request", "merged").starts_with("is:pr is:merged sort"));
        assert!(of("pull_request", "all").starts_with("is:pr sort"));
        assert!(of("issue", "closed").starts_with("is:issue is:closed sort"));
    }

    #[test]
    fn filters_and_words() {
        let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "sort": "oldest", "search": "  #482 ",
            "filters": { "author": "app/acme-agent", "reviewer": "@me", "labels": ["good first issue", "bug"], "not_labels": ["idea"],
                "draft": false, "review": "none", "checks": "failed" } });
        assert_eq!(
            words(request),
            [
                "is:pr is:open sort:created-asc author:app/acme-agent review-requested:@me \
              label:\"good first issue\" label:\"bug\" -label:\"idea\" draft:false review:none status:failure repo:acme/shop 482"
            ]
        );
        for wrong in [
            json!({ "author": "leo repo:other/one" }),
            json!({ "labels": ["a\" repo:other/one \""] }),
            json!({ "assignee": "" }),
        ] {
            let request = asked(json!({ "kind": "issue", "filters": wrong }));
            assert!(is_invalid(request.searches(&[])));
        }
        let long = json!({ "kind": "issue", "search": "x".repeat(201) });
        assert!(is_invalid(asked(long).searches(&[])));
        // What somebody looks for is not a place for the rest of the search.
        let braces = words(json!({ "kind": "issue", "search": "{mine}" }));
        assert!(braces.iter().all(|w| w.ends_with(" {mine}")));
    }

    #[test]
    fn what_github_cannot_tell_is_named() {
        let all = json!({ "kind": "issue", "mine": "review", "state": "merged", "view": "1",
            "filters": { "reviewer": "leo", "draft": true, "review": "approved", "checks": "passed" } });
        assert_eq!(
            asked(all).unsupported(),
            [
                "view", "mine", "state", "reviewer", "draft", "review", "checks"
            ]
        );
        let pulls = json!({ "kind": "pull_request", "mine": "review", "state": "merged" });
        assert!(asked(pulls).unsupported().is_empty());
    }

    #[test]
    fn a_cursor_holds_for_its_own_list() {
        let request = asked(json!({ "kind": "pull_request" }));
        let searches = vec![("github:default".to_string(), request.searches(&[]).unwrap())];
        let question = request.question().unwrap();
        let (start, _) = Cursor::read(None, &question, &searches).unwrap();
        assert_eq!(start, [vec![Place::Start; 3]]);
        let of = |places: Vec<Place>| {
            let (source, searches) = &searches[0];
            vec![Part::new(source.clone(), searches, places)]
        };
        let places = vec![Place::After("c9".into()), Place::End, Place::Start];
        let cursor = Cursor::next(&question, of(places.clone())).unwrap();
        let read = Cursor::read(Some(&cursor), &question, &searches).unwrap();
        assert_eq!(read, (vec![places.clone()], Vec::new()));
        for (cursor, question) in [(cursor.as_str(), "another"), ("bm8", question.as_str())] {
            assert!(is_invalid(Cursor::read(Some(cursor), question, &searches)));
        }
        assert_eq!(Cursor::next(&question, of(vec![Place::End; 3])), None);

        // A source that isn't there now keeps its place, and one that is new
        // starts at the first.
        let other = [("github:other".to_string(), searches[0].1.clone())];
        let (start, waits) = Cursor::read(Some(&cursor), &question, &other).unwrap();
        assert_eq!((start, waits), (vec![vec![Place::Start; 3]], of(places)));
        // The same one with other repositories is another list.
        let shop = asked(json!({ "kind": "pull_request", "places": ["acme/shop"] }));
        assert_ne!(shop.question().unwrap(), question);
        let mut others = searches.clone();
        others[0].1[0].words.push_str(" repo:acme/shop");
        assert!(is_invalid(Cursor::read(Some(&cursor), &question, &others)));
    }
}
