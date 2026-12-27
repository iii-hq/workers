//! `github::repo::overview`: one repository's lists with the same facts as
//! `github::pending`; `github::repo::choices`: what a pull request or an issue
//! of it can be given.

use std::sync::LazyLock;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::facts::{self, Card, FRAGMENTS, Kind, Person, nodes, some, text};
use super::gh::{Problem, Rate, Repo, failure, graphql};
use super::kept::Kept;
use super::pending::new_for;
use super::who::answered;
use crate::config::Config;
use crate::repo;

pub const OVERVIEW_ID: &str = "github::repo::overview";
pub const OVERVIEW_DESC: &str = "Read-only. One repository: its open pull requests and issues, the last updated first and 50 of each at most, with checks, reviews and what waits for the signed-in person, and its open milestones with how much of each is done. `closed` lists the closed ones, `search` the ones that match.";

pub const CHOICES_ID: &str = "github::repo::choices";
pub const CHOICES_DESC: &str = "Read-only. What an issue or a pull request of a repository can be given: its labels, the people it can be assigned to and its open milestones; with the `number` of a pull request, who GitHub suggests to review it.";

const EACH: u64 = 50;
/// GitHub refuses a longer search.
const SEARCH_CHARS: usize = 200;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OverviewRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// The closed and merged ones instead of the open ones.
    pub closed: Option<bool>,
    /// Only what matches: words, a number, or GitHub's search qualifiers
    /// (`author:mira label:bug`).
    pub search: Option<String>,
    /// Read GitHub again instead of answering what was read in the last 20
    /// seconds.
    pub fresh: Option<bool>,
}

/// `github::repo::overview` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OverviewResponse {
    /// Who gh is signed in as.
    pub viewer: Person,
    /// The GitHub host that answered, where `viewer` is signed in.
    pub host: String,
    /// When GitHub was read (RFC 3339).
    pub read_at: String,
    /// Why this is an older answer, when GitHub did not give a new one.
    pub late: Option<Problem>,
    /// Ask again after this many milliseconds.
    pub refresh_ms: u64,
    /// `owner/name`.
    pub repo: String,
    pub description: Option<String>,
    pub url: String,
    pub private: bool,
    pub archived: bool,
    /// False where the repository has its issues turned off.
    pub has_issues: bool,
    /// True when the person can label, assign and close there.
    pub can_triage: bool,
    /// Open pull requests and issues, whatever was asked for.
    pub open_prs: u64,
    pub open_issues: u64,
    /// Its open milestones, the first due first.
    pub milestones: Vec<Milestone>,
    pub prs: Vec<Card>,
    /// How many there are of what was asked for; `prs` has the first 50.
    pub prs_total: u64,
    pub issues: Vec<Card>,
    pub issues_total: u64,
    pub problems: Vec<Problem>,
}

/// A milestone and how much of it is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Milestone {
    pub number: u64,
    pub title: String,
    pub due_on: Option<String>,
    /// Issues and pull requests in it that are open.
    pub open: u64,
    /// The ones that are closed or merged.
    pub closed: u64,
}

pub(crate) const MILESTONE: &str = "
fragment Progress on Milestone { number title dueOn openIssueCount closedIssueCount }";

pub(crate) fn milestone(node: &Value) -> Option<Milestone> {
    Some(Milestone {
        number: node["number"].as_u64()?,
        title: text(&node["title"]),
        due_on: some(&node["dueOn"]),
        open: node["openIssueCount"].as_u64().unwrap_or(0),
        closed: node["closedIssueCount"].as_u64().unwrap_or(0),
    })
}

/// The query for the lists of a repository, or of a search in it.
pub(crate) fn query(search: bool) -> String {
    let (vars, pages) = if search {
        (
            "$prSearch: String!, $issueSearch: String!",
            format!(
                "  prs: search(query: $prSearch, type: ISSUE, first: {EACH}) {{ total: issueCount nodes {{ ...PullCard }} }}
  issues: search(query: $issueSearch, type: ISSUE, first: {EACH}) {{ total: issueCount nodes {{ ...IssueCard }} }}\n"
            ),
        )
    } else {
        (
            "$prStates: [PullRequestState!], $issueStates: [IssueState!]",
            format!(
                "  lists: repository(owner: $owner, name: $name) {{
    prs: pullRequests(states: $prStates, first: {EACH}, orderBy: {{ field: UPDATED_AT, direction: DESC }}) {{ total: totalCount nodes {{ ...PullCard }} }}
    issues(states: $issueStates, first: {EACH}, orderBy: {{ field: UPDATED_AT, direction: DESC }}) {{ total: totalCount nodes {{ ...IssueCard }} }}
  }}\n"
            ),
        )
    };
    format!(
        "query($owner: String!, $name: String!, {vars}) {{
  viewer {{ ...Who url }}
  rateLimit {{ limit remaining resetAt }}
  repository(owner: $owner, name: $name) {{
    nameWithOwner description url isPrivate isArchived hasIssuesEnabled viewerPermission
    openPrs: pullRequests(states: OPEN) {{ totalCount }}
    openIssues: issues(states: OPEN) {{ totalCount }}
    milestones(first: 10, states: OPEN, orderBy: {{ field: DUE_DATE, direction: ASC }}) {{ nodes {{ ...Progress }} }}
  }}
{pages}}}{MILESTONE}{FRAGMENTS}"
    )
}

fn variables(repo: &Repo, closed: bool, search: Option<&str>) -> Value {
    let mut vars = json!({ "owner": repo.owner, "name": repo.name });
    if let Some(words) = search {
        let state = if closed { "is:closed" } else { "is:open" };
        // `#482` finds the number.
        let words = match words.strip_prefix('#') {
            Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => n,
            _ => words,
        };
        for (name, kind) in [("prSearch", "is:pr"), ("issueSearch", "is:issue")] {
            vars[name] = json!(format!(
                "repo:{}/{} {kind} {state} sort:updated-desc {words}",
                repo.owner, repo.name
            ));
        }
    } else if closed {
        vars["prStates"] = json!(["CLOSED", "MERGED"]);
        vars["issueStates"] = json!(["CLOSED"]);
    } else {
        vars["prStates"] = json!(["OPEN"]);
        vars["issueStates"] = json!(["OPEN"]);
    }
    vars
}

pub(crate) fn can_triage(permission: &Value) -> bool {
    can_write(permission) || matches!(permission.as_str(), Some("TRIAGE" | "TRIAGE_PLUS"))
}

pub(crate) fn can_write(permission: &Value) -> bool {
    matches!(permission.as_str(), Some("WRITE" | "MAINTAIN" | "ADMIN"))
}

/// A `repo:` in somebody's search would bring rows of another repository.
fn rows(page: &Value, viewer: &str, repo: &str) -> Vec<Card> {
    nodes(page)
        .iter()
        .filter_map(|node| {
            let mut card = facts::card(node).filter(|card| card.repo == repo)?;
            card.waits = match card.kind {
                Kind::Pr => facts::pull_waits(node, &card, viewer, false),
                Kind::Issue => facts::issue_waits(node, &card, viewer),
            };
            Some(card)
        })
        .collect()
}

pub(crate) fn assess(data: &Value) -> Option<OverviewResponse> {
    let repo = &data["repository"];
    let lists = if data["lists"].is_object() {
        &data["lists"]
    } else {
        data
    };
    let viewer = Person::read(&data["viewer"]);
    let rate = Rate::read(data);
    let name = some(&repo["nameWithOwner"])?;
    let total = |key: &str| lists[key]["total"].as_u64().unwrap_or(0);
    Some(OverviewResponse {
        read_at: String::new(),
        late: None,
        refresh_ms: Rate::list_refresh_ms(rate.as_ref(), chrono::Utc::now()),
        prs: rows(&lists["prs"], &viewer.login, &name),
        issues: rows(&lists["issues"], &viewer.login, &name),
        repo: name,
        description: some(&repo["description"]),
        url: text(&repo["url"]),
        private: repo["isPrivate"] == true,
        archived: repo["isArchived"] == true,
        has_issues: repo["hasIssuesEnabled"] == true,
        can_triage: can_triage(&repo["viewerPermission"]),
        open_prs: repo["openPrs"]["totalCount"].as_u64().unwrap_or(0),
        open_issues: repo["openIssues"]["totalCount"].as_u64().unwrap_or(0),
        milestones: nodes(&repo["milestones"])
            .iter()
            .filter_map(milestone)
            .collect(),
        prs_total: total("prs"),
        issues_total: total("issues"),
        problems: Vec::new(),
        viewer,
        host: facts::host_of(&data["viewer"]),
    })
}

pub(crate) static KEPT: LazyLock<Kept<OverviewResponse>> = LazyLock::new(Kept::new);

pub(crate) async fn overview(cfg: &Config, r: &OverviewRequest) -> Result<OverviewResponse, Error> {
    let repo = Repo::from(&r.repo);
    let closed = r.closed == Some(true);
    let words = r.search.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if words.is_some_and(|w| w.chars().count() > SEARCH_CHARS) {
        return Err(failure(
            "invalid_search",
            format!("a search has {SEARCH_CHARS} characters at most"),
        ));
    }
    let host = repo.host.as_deref();
    let of = json!([repo.full(), closed, words]);
    let got = answered(&KEPT, cfg, host, &of, r.fresh == Some(true), || async {
        let vars = variables(&repo, closed, words);
        let answer = graphql(cfg, host, &query(words.is_some()), vars).await?;
        let mut found = assess(&answer.data)
            .ok_or_else(|| failure("not_found", format!("{} is not there", repo.full())))?;
        found.problems = answer.problems;
        let new_for = new_for(Rate::read(&answer.data).as_ref());
        Ok((found, new_for))
    })
    .await?;
    Ok(OverviewResponse {
        read_at: got.read_at(),
        late: got.late,
        ..(*got.value).clone()
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChoicesRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// A pull request of it, to know who could review that one.
    pub number: Option<u64>,
}

/// `github::repo::choices` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ChoicesResponse {
    /// The first 100 labels, by name.
    pub labels: Vec<LabelChoice>,
    /// The first 100 people it can be assigned to.
    pub people: Vec<Person>,
    pub milestones: Vec<Milestone>,
    /// How many labels and people there are beyond those.
    pub more_labels: u64,
    pub more_people: u64,
    /// Who GitHub suggests for a review of the pull request `number`.
    pub suggested: Vec<Suggested>,
}

/// Somebody who knows what a pull request changes, by GitHub's account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Suggested {
    pub who: Person,
    /// They committed to what it changes.
    pub wrote: bool,
    /// They commented on it in other reviews.
    pub reviewed: bool,
}

/// A label with what it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LabelChoice {
    pub name: String,
    /// Six hexadecimal digits, without `#`.
    pub color: String,
    pub description: Option<String>,
}

/// `of_pull` asks for the reviewers of a `$number` too, which takes GitHub a
/// moment to work out.
pub(crate) fn choices_query(of_pull: bool) -> String {
    let (number, reviewers) = if of_pull {
        (
            ", $number: Int!",
            "    pullRequest(number: $number) { suggestedReviewers { isAuthor isCommenter reviewer { __typename login name } } }\n",
        )
    } else {
        ("", "")
    };
    format!(
        "query($owner: String!, $name: String!{number}) {{
  repository(owner: $owner, name: $name) {{
{reviewers}{CHOICES}
  }}
}}
fragment Progress on Milestone {{ number title dueOn openIssueCount closedIssueCount }}"
    )
}

const CHOICES: &str = "    labels(first: 100, orderBy: { field: NAME, direction: ASC }) { totalCount nodes { name color description } }
    assignableUsers(first: 100) { totalCount nodes { __typename login name } }
    milestones(first: 30, states: OPEN, orderBy: { field: DUE_DATE, direction: ASC }) { nodes { ...Progress } }";

pub(crate) fn assess_choices(repo: &Value) -> ChoicesResponse {
    let more = |key: &str, read: usize| {
        repo[key]["totalCount"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(read as u64)
    };
    let labels: Vec<LabelChoice> = nodes(&repo["labels"])
        .iter()
        .map(|l| LabelChoice {
            name: text(&l["name"]),
            color: text(&l["color"]),
            description: some(&l["description"]),
        })
        .collect();
    let people: Vec<Person> = nodes(&repo["assignableUsers"])
        .iter()
        .map(Person::read)
        .collect();
    ChoicesResponse {
        more_labels: more("labels", labels.len()),
        more_people: more("assignableUsers", people.len()),
        labels,
        people,
        suggested: repo["pullRequest"]["suggestedReviewers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["reviewer"].is_object())
            .map(|s| Suggested {
                who: Person::read(&s["reviewer"]),
                wrote: s["isAuthor"] == true,
                reviewed: s["isCommenter"] == true,
            })
            .collect(),
        milestones: nodes(&repo["milestones"])
            .iter()
            .filter_map(milestone)
            .collect(),
    }
}

pub(crate) static KEPT_CHOICES: LazyLock<Kept<ChoicesResponse>> = LazyLock::new(Kept::new);

pub(crate) async fn choices(cfg: &Config, r: &ChoicesRequest) -> Result<ChoicesResponse, Error> {
    let repo = Repo::from(&r.repo);
    let host = repo.host.as_deref();
    let of = json!([repo.full(), r.number]);
    let got = answered(&KEPT_CHOICES, cfg, host, &of, false, || async {
        let mut vars = json!({ "owner": repo.owner, "name": repo.name });
        if let Some(number) = r.number {
            vars["number"] = json!(number);
        }
        let answer = graphql(cfg, host, &choices_query(r.number.is_some()), vars).await?;
        let found = &answer.data["repository"];
        if !found.is_object() {
            let said = format!("{} is not there", repo.full());
            return Err(failure("not_found", said));
        }
        Ok((assess_choices(found), Duration::from_secs(120)))
    })
    .await?;
    Ok((*got.value).clone())
}

#[cfg(test)]
mod tests {
    use super::super::facts::tests::pull_node;
    use super::*;

    fn data(lists: Value) -> Value {
        let mut data = json!({
            "viewer": { "__typename": "User", "login": "ana", "name": "Ana" },
            "repository": {
                "nameWithOwner": "acme/shop", "description": "The shop", "url": "https://github.com/acme/shop",
                "isPrivate": true, "isArchived": false, "hasIssuesEnabled": true, "viewerPermission": "WRITE",
                "openPrs": { "totalCount": 6 }, "openIssues": { "totalCount": 12 },
                "milestones": { "nodes": [{ "number": 4, "title": "2.4", "dueOn": null, "openIssueCount": 3, "closedIssueCount": 11 }] }
            }
        });
        for (key, value) in lists.as_object().unwrap() {
            data[key] = value.clone();
        }
        data
    }

    #[test]
    fn a_repository_with_its_lists_and_its_release() {
        let r = assess(&data(json!({ "lists": {
            "prs": { "total": 6, "nodes": [pull_node(json!({}))] }, "issues": { "total": 12, "nodes": [null] }
        } })))
        .unwrap();
        assert_eq!(
            (r.open_prs, r.prs_total, r.prs.len(), r.issues.len()),
            (6, 6, 1, 0)
        );
        assert_eq!((r.milestones[0].open, r.milestones[0].closed), (3, 11));
        assert!(r.can_triage && r.prs[0].waits.is_some());
        assert!(assess(&json!({ "repository": null })).is_none());
    }

    #[test]
    fn a_search_keeps_to_the_repository() {
        let repo = Repo::from(&"acme/shop".parse().unwrap());
        let vars = variables(&repo, false, Some("#482"));
        assert_eq!(
            vars["prSearch"],
            "repo:acme/shop is:pr is:open sort:updated-desc 482"
        );
        let vars = variables(&repo, true, Some("author:mira cart"));
        assert_eq!(
            vars["issueSearch"],
            "repo:acme/shop is:issue is:closed sort:updated-desc author:mira cart"
        );
        assert!(query(true).contains("search(query: $prSearch"));
        assert_eq!(
            variables(&repo, true, None)["prStates"],
            json!(["CLOSED", "MERGED"])
        );
    }

    #[test]
    fn what_can_be_given_says_how_many_it_left_out() {
        let c = assess_choices(&json!({
            "labels": { "totalCount": 130, "nodes": [{ "name": "bug", "color": "e11d48", "description": "" }] },
            "assignableUsers": { "totalCount": 1, "nodes": [{ "__typename": "User", "login": "mira", "name": "Mira" }] },
            "milestones": { "nodes": [] }
        }));
        assert_eq!((c.more_labels, c.more_people), (129, 0));
        assert_eq!(c.labels[0].description, None);
    }
}
