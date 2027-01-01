//! The reads. Each is one request, or two where a name has to be looked up first.
use std::sync::Arc;

use reqwest::Method;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::config::{Live, Site};
use crate::connection::{Atlassian, Change, Get};
use crate::error::{Failure, Res, codes};
use crate::jira::adf::parts;
use crate::jira::issue_ref::{IssueRef, project_key};
use crate::jira::shapes::{
    Board, Comment, Field, Issue, IssueKind, IssueList, IssueRow, Linked, Page, Person, Project,
    Sprint, Transition, exact, list, words,
};
use crate::text::{listed, plain, quoted};

const ROW_FIELDS: &str = "summary,status,issuetype,priority,assignee,updated";
const ISSUE_FIELDS: &str = "summary,status,issuetype,priority,assignee,updated,reporter,description,labels,duedate,resolution,parent,subtasks,created";
/// Characters of a description in one answer, and of each comment in a list. A part can be a little longer.
const DESCRIPTION: usize = 20_000;
const COMMENT: usize = 8_000;
/// It goes into the address.
const MOST_JQL: usize = 4_000;
const PEOPLE_AT_ONCE: u64 = 50;
/// Jira looks at no more of them.
const MOST_PEOPLE: u64 = 1_000;
const MOST_PAGES: usize = 20;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    /// Jira's query language, e.g. `assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC`. Jira
    /// refuses one without any condition.
    pub jql: String,
    /// The site, by its name in the settings or its address. Needed only with several and no default.
    pub site: Option<String>,
    /// How many, 1 to 100. 25 without it.
    pub limit: Option<u64>,
    /// From the answer before.
    pub next_page_token: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    pub site: Option<String>,
    /// Which part of a long description: `description_next` of the answer before. The first without it.
    pub description_part: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentsRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    pub site: Option<String>,
    /// How many, 1 to 100. 25 without it.
    pub limit: Option<u64>,
    /// `next` of the answer before.
    pub from: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeopleRequest {
    /// A part of the name.
    pub query: String,
    /// Only people an issue of this project can be given to, by its key.
    pub project: Option<String>,
    pub site: Option<String>,
    /// `next` of the answer before.
    pub from: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectsRequest {
    /// A part of the name or the key. All without it.
    pub query: Option<String>,
    pub site: Option<String>,
    /// `next` of the answer before.
    pub from: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FieldsRequest {
    /// The project's key.
    pub project: String,
    /// The kind of issue, by its name or id, e.g. `Bug`.
    pub issue_kind: String,
    pub site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardsRequest {
    /// Only boards of this project, by its key.
    pub project: Option<String>,
    pub site: Option<String>,
    /// `next` of the answer before.
    pub from: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SprintsRequest {
    /// The board's id.
    pub board: u64,
    /// Those that are active or to come without it.
    pub state: Option<SprintState>,
    pub site: Option<String>,
    /// `next` of the answer before.
    pub from: Option<u64>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SprintState {
    Active,
    Future,
    Closed,
}

/// Jira's reads at one of the sites.
pub struct Jira<'a> {
    atlassian: &'a Atlassian,
    site: Arc<Site>,
}

impl<'a> Jira<'a> {
    pub fn at(live: &Live, atlassian: &'a Atlassian, site: Option<&str>) -> Res<Self> {
        Ok(Self {
            atlassian,
            site: live.site(site)?,
        })
    }

    /// The site's name in the settings.
    pub fn site(&self) -> &str {
        &self.site.name
    }

    /// The site an issue is on: its address says so, and a `site` beside it has to be the same one.
    pub fn of_issue(
        live: &Live,
        atlassian: &'a Atlassian,
        site: Option<&str>,
        issue: &str,
    ) -> Res<(Self, String)> {
        let IssueRef { key, host } = IssueRef::parse(issue)?;
        let own = Self::at(live, atlassian, site.or(host.as_deref()))?;
        if host.is_some_and(|host| host != own.site.host) {
            return Err(Failure::new(
                codes::INVALID_REQUEST,
                "the issue's address is on another site than `site`",
            ));
        }
        Ok((own, key))
    }

    pub(super) async fn read(&self, path: &[&str], query: &[(&str, &str)]) -> Res<Value> {
        self.atlassian.get(&self.site, Get { path, query }).await
    }

    pub(super) async fn change(&self, method: Method, path: &[&str], body: &Value) -> Res<Value> {
        let change = Change { method, path, body };
        self.atlassian.change(&self.site, change).await
    }

    /// The key of an issue that has to be on this site.
    pub(super) fn own_key(&self, issue: &str) -> Res<String> {
        let IssueRef { key, host } = IssueRef::parse(issue)?;
        match host {
            Some(host) if host != self.site.host => Err(Failure::new(
                codes::INVALID_REQUEST,
                "all issues of a call are on one site",
            )),
            _ => Ok(key),
        }
    }

    /// Made here: Jira's own `self` is an address of its API.
    pub(super) fn browse(&self, key: &str) -> String {
        format!("https://{}/browse/{key}", self.site.host)
    }

    pub async fn search(&self, request: &SearchRequest) -> Res<IssueList> {
        let jql = request.jql.trim();
        if jql.is_empty() || jql.chars().count() > MOST_JQL {
            return Err(Failure::new(
                codes::INVALID_REQUEST,
                format!("`jql` is a query of 1 to {MOST_JQL} characters"),
            ));
        }
        let limit = limit(request.limit)?;
        let mut query = vec![
            ("jql", jql),
            ("maxResults", limit.as_str()),
            ("fields", ROW_FIELDS),
        ];
        if let Some(token) = &request.next_page_token {
            query.push(("nextPageToken", token));
        }
        let answer = self
            .read(&["rest", "api", "3", "search", "jql"], &query)
            .await?;
        // Without the list it is no answer to a search, and not "nothing found".
        expect(&answer, "issues")?;
        let row = |one: &Value| IssueRow::read(one, |key| self.browse(key));
        Ok(IssueList {
            issues: list(&answer, "issues").filter_map(row).collect(),
            next_page_token: exact(&answer, "nextPageToken").filter(|_| answer["isLast"] != true),
        })
    }

    pub async fn issue(&self, key: &str, part: usize) -> Res<Issue> {
        let query = [("fields", ISSUE_FIELDS), ("expand", "transitions")];
        let answer = self
            .read(&["rest", "api", "3", "issue", key], &query)
            .await?;
        let row = IssueRow::read(&answer, |key| self.browse(key));
        let row = row.ok_or_else(|| Failure::unreadable("Jira's answer has no issue in it"))?;
        let fields = &answer["fields"];
        let description = fields["description"].clone();
        let mut all = off_the_runtime(move || parts(&description, DESCRIPTION)).await?;
        let next = (part + 1 < all.len()).then_some(part + 1);
        let description = match part < all.len() {
            true => all.swap_remove(part),
            false if part == 0 => String::new(),
            false => {
                return Err(Failure::new(
                    codes::INVALID_REQUEST,
                    format!("the description has {} parts, counted from 0", all.len()),
                ));
            }
        };
        let label = |one: &Value| one.as_str().map(plain);
        Ok(Issue {
            row,
            reporter: Person::read(&fields["reporter"]),
            description,
            description_next: next,
            labels: list(fields, "labels").filter_map(label).collect(),
            due: words(fields, "duedate"),
            resolution: words(&fields["resolution"], "name"),
            parent: Linked::read(&fields["parent"]),
            subtasks: list(fields, "subtasks").filter_map(Linked::read).collect(),
            transitions: list(&answer, "transitions")
                .filter_map(Transition::read)
                .collect(),
            created: words(fields, "created"),
        })
    }

    /// The newest first.
    pub async fn comments(&self, key: &str, asked: Option<u64>, from: u64) -> Res<Page<Comment>> {
        let (limit, start) = (limit(asked)?, from.to_string());
        let query = [
            ("maxResults", limit.as_str()),
            ("startAt", start.as_str()),
            ("orderBy", "-created"),
        ];
        let path = ["rest", "api", "3", "issue", key, "comment"];
        let answer = self.read(&path, &query).await?;
        let read = move || {
            page(&answer, "comments", from, |one| {
                let mut all = parts(&one["body"], COMMENT).into_iter();
                let text = all.next().unwrap_or_default();
                Comment::read(one, text, all.next().is_some())
            })
        };
        off_the_runtime(read).await?
    }

    /// Jira counts before it leaves out who can't be given an issue, and doesn't say whether there are more. So `next` is
    /// there whenever somebody can still come.
    pub async fn people(&self, query: &str, project: Option<&str>, from: u64) -> Res<Page<Person>> {
        let query = query.trim();
        if query.is_empty() {
            return Err(Failure::new(
                codes::INVALID_REQUEST,
                "`query` is a part of the name",
            ));
        }
        let project = project.map(project_key).transpose()?;
        let start = from.to_string();
        let mut asked = vec![
            ("query", query),
            ("startAt", start.as_str()),
            ("maxResults", "50"),
        ];
        let path: &[&str] = match &project {
            Some(key) => {
                asked.push(("project", key));
                &["rest", "api", "3", "user", "assignable", "search"]
            }
            None => &["rest", "api", "3", "user", "search"],
        };
        let answer = self.read(path, &asked).await?;
        let all = answer.as_array().ok_or_else(not_a_list)?;
        // Apps have accounts too, and those who left are switched off.
        let is_person = |one: &&Value| one["active"] != false && one["accountType"] != "app";
        let next = from.saturating_add(PEOPLE_AT_ONCE);
        let can_go_on = match project {
            Some(_) => !all.is_empty() || from == 0,
            None => all.len() as u64 >= PEOPLE_AT_ONCE,
        };
        Ok(Page {
            items: all
                .iter()
                .filter(is_person)
                .filter_map(Person::read)
                .collect(),
            next: (can_go_on && next < MOST_PEOPLE).then_some(next),
        })
    }

    pub async fn projects(&self, query: Option<&str>, from: u64) -> Res<Page<Project>> {
        let start = from.to_string();
        let mut asked = vec![
            ("startAt", start.as_str()),
            ("maxResults", "50"),
            ("expand", "issueTypes"),
        ];
        if let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) {
            asked.push(("query", query));
        }
        let answer = self
            .read(&["rest", "api", "3", "project", "search"], &asked)
            .await?;
        page(&answer, "values", from, Project::read)
    }

    /// What a new issue of this kind can or has to say.
    pub async fn fields(&self, project: &str, kind: &str) -> Res<Page<Field>> {
        let project = project_key(project)?;
        let path = [
            "rest",
            "api",
            "3",
            "issue",
            "createmeta",
            project.as_str(),
            "issuetypes",
        ];
        let kinds = self.all(&path, "issueTypes", IssueKind::read).await?;
        let wanted = kind.trim();
        let by_name =
            |one: &&IssueKind| one.id == wanted || one.name.to_lowercase() == wanted.to_lowercase();
        let found = kinds.iter().find(by_name).ok_or_else(|| {
            let names = listed(kinds.iter().map(|one| quoted(&one.name)));
            Failure::new(
                codes::NOT_FOUND,
                format!("this project has no such kind of issue. It has: {}", names),
            )
        })?;
        if !found.id.chars().all(|c| c.is_ascii_digit()) {
            return Err(Failure::unreadable(
                "Jira's answer has no id for this kind of issue",
            ));
        }
        let mut path = path.to_vec();
        path.push(&found.id);
        Ok(Page {
            items: self.all(&path, "fields", Field::read).await?,
            next: None,
        })
    }

    /// The whole of a list that Jira gives out in pages.
    async fn all<T>(
        &self,
        path: &[&str],
        name: &str,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Res<Vec<T>> {
        let (mut all, mut from) = (Vec::new(), 0);
        for _ in 0..MOST_PAGES {
            let start = from.to_string();
            let query = [("startAt", start.as_str()), ("maxResults", "200")];
            let answer = self.read(path, &query).await?;
            // Jira Cloud and its documentation name this list differently in places.
            let name = if answer[name].is_array() {
                name
            } else {
                "values"
            };
            let page = page(&answer, name, from, &read)?;
            all.extend(page.items);
            match page.next {
                Some(next) => from = next,
                None => return Ok(all),
            }
        }
        Err(Failure::unreadable("Jira's list has no end"))
    }

    pub async fn boards(&self, project: Option<&str>, from: u64) -> Res<Page<Board>> {
        let (start, project) = (from.to_string(), project.map(project_key).transpose()?);
        let mut asked = vec![("startAt", start.as_str()), ("maxResults", "50")];
        if let Some(project) = &project {
            asked.push(("projectKeyOrId", project));
        }
        let answer = self
            .read(&["rest", "agile", "1.0", "board"], &asked)
            .await?;
        page(&answer, "values", from, Board::read)
    }

    pub async fn sprints(
        &self,
        board: u64,
        state: Option<SprintState>,
        from: u64,
    ) -> Res<Page<Sprint>> {
        let (start, board) = (from.to_string(), board.to_string());
        let state = match state {
            None => "active,future",
            Some(SprintState::Active) => "active",
            Some(SprintState::Future) => "future",
            Some(SprintState::Closed) => "closed",
        };
        let asked = [
            ("startAt", start.as_str()),
            ("maxResults", "50"),
            ("state", state),
        ];
        let answer = self
            .read(
                &["rest", "agile", "1.0", "board", board.as_str(), "sprint"],
                &asked,
            )
            .await?;
        page(&answer, "values", from, Sprint::read)
    }
}

/// Other people's texts can be long: turning them into Markdown holds up nobody else's call.
async fn off_the_runtime<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Failure::unreadable("a text of this issue could not be read"))
}

fn limit(asked: Option<u64>) -> Res<String> {
    match asked.unwrap_or(25) {
        limit @ 1..=100 => Ok(limit.to_string()),
        _ => Err(Failure::new(codes::INVALID_REQUEST, "`limit` is 1 to 100")),
    }
}

fn not_a_list() -> Failure {
    Failure::unreadable("Jira's answer has another form than expected")
}

fn expect(answer: &Value, name: &str) -> Res<()> {
    answer[name].is_array().then_some(()).ok_or_else(not_a_list)
}

/// A page of a counted list. Where the next one begins is counted here: a page can be shorter than asked for.
fn page<T>(
    answer: &Value,
    name: &str,
    from: u64,
    read: impl Fn(&Value) -> Option<T>,
) -> Res<Page<T>> {
    expect(answer, name)?;
    let got = answer[name].as_array().map_or(0, Vec::len) as u64;
    let next = from.saturating_add(got);
    let is_last = match (answer["isLast"].as_bool(), answer["total"].as_u64()) {
        (Some(is_last), _) => is_last,
        (None, Some(total)) => next >= total,
        (None, None) => true,
    };
    Ok(Page {
        items: list(answer, name).filter_map(read).collect(),
        next: (got > 0 && !is_last).then_some(next),
    })
}
