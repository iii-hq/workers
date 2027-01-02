//! The changes. Each reads what it replaces first and answers it, so that somebody can put it back. When that can't be
//! read, nothing is changed. A change is sent once.
use std::collections::{BTreeMap, BTreeSet};

use reqwest::Method;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use crate::error::{Failure, Res, codes};
use crate::jira::adf::{not_in_markdown, to_markdown};
use crate::jira::issue_ref::project_key;
use crate::jira::markdown::to_adf;
use crate::jira::reads::Jira;
use crate::jira::shapes::{Comment, Issue, Person, exact, list, words};
use crate::text::{clean, listed, plain_lines, quoted};

/// In these everybody who reads a comment is on the team. In any other kind of project it may go to a customer.
const TEAM_PROJECTS: [&str; 3] = ["software", "business", "product_discovery"];
const MOST_IN_A_SPRINT_CALL: usize = 20;

/// Fields a site made itself, by their ids (`customfield_10001`), in the form Jira's own API takes.
type OwnFields = BTreeMap<String, Value>;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    /// The project's key.
    pub project: String,
    /// The kind of issue, by its name or id, e.g. `Bug`.
    pub issue_kind: String,
    pub title: String,
    /// Markdown.
    pub description: Option<String>,
    /// An account id, from `atlassian::jira::users::find`.
    pub assignee: Option<String>,
    pub priority: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// `2027-01-31`.
    pub due: Option<String>,
    /// The issue it belongs to. A subtask needs one.
    pub parent: Option<String>,
    /// The site's own fields by their ids, as `atlassian::jira::fields::list` names them, in the form Jira's API takes.
    #[serde(default)]
    pub fields: OwnFields,
    pub site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    pub title: Option<String>,
    /// Markdown. It takes the place of the whole description.
    pub description: Option<String>,
    /// Markdown that goes to the end of the description. What is there stays as it is.
    pub add_to_description: Option<String>,
    /// With `description` or `fields`: what the old text holds and Markdown can't bring back, in the words of the error WOULD_LOSE.
    /// Without it such a description isn't replaced.
    #[serde(default)]
    pub loses: Vec<String>,
    /// An account id, or null for nobody.
    #[serde(default, deserialize_with = "given")]
    pub assignee: Option<Option<String>>,
    pub priority: Option<String>,
    /// `2027-01-31`, or null for none.
    #[serde(default, deserialize_with = "given")]
    pub due: Option<Option<String>>,
    /// All labels it has from now on. To leave the others alone use `add_labels` and `remove_labels`.
    pub labels: Option<Vec<String>>,
    #[serde(default)]
    pub add_labels: Vec<String>,
    #[serde(default)]
    pub remove_labels: Vec<String>,
    /// The site's own fields by their ids, in the form Jira's API takes.
    #[serde(default)]
    pub fields: OwnFields,
    pub site: Option<String>,
}

/// Tells null from a field that is left out.
fn given<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(value).map(Some)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransitionRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    /// The step's id or name, or the status it leads to.
    pub to: String,
    /// Markdown. Refused in a service desk project, where the customer could read it.
    pub comment: Option<String>,
    /// How it was resolved, by name, where the step asks for that.
    pub resolution: Option<String>,
    /// The site's own fields the step asks for, by their ids, in the form Jira's API takes.
    #[serde(default)]
    pub fields: OwnFields,
    /// With `fields`: what an old text holds and the answer can't give back, in the words of the error WOULD_LOSE.
    #[serde(default)]
    pub loses: Vec<String>,
    pub site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    /// Markdown.
    pub text: String,
    /// Only this role or group may read it.
    pub visible_to: Option<VisibleTo>,
    pub site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VisibleTo {
    pub kind: VisibleKind,
    pub name: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VisibleKind {
    Role,
    Group,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentUpdateRequest {
    /// Its key, such as `WEB-12`, or its address in a browser.
    pub issue: String,
    /// The comment's id, from `atlassian::jira::comments::list`.
    pub comment: String,
    /// Markdown. It takes the place of the whole comment.
    pub text: String,
    /// What the old comment holds and Markdown can't bring back, in the words of the error WOULD_LOSE.
    #[serde(default)]
    pub loses: Vec<String>,
    pub site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SprintAddRequest {
    /// The sprint's id.
    pub sprint: u64,
    /// Up to 20 issues, by their keys or addresses.
    pub issues: Vec<String>,
    pub site: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Created {
    pub key: String,
    pub url: String,
    /// The new issue as Jira has it. Absent: it was made, and could not be read right after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<Issue>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Changed {
    pub key: String,
    pub url: String,
    /// What was changed, as it was before: other people's words where they are texts. A description is in Markdown,
    /// which can't hold everything Jira can.
    pub before: Map<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommentChanged {
    pub id: String,
    /// The comment as it was before.
    pub before: Comment,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SprintChanged {
    pub sprint: u64,
    /// The sprint each issue was in, by its key. Null: none.
    pub before: BTreeMap<String, Option<SprintBefore>>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct SprintBefore {
    pub id: u64,
    pub name: String,
}

fn invalid(why: impl Into<String>) -> Failure {
    Failure::new(codes::INVALID_REQUEST, why)
}

fn title(text: &str) -> Res<String> {
    let text = clean(text).trim().to_owned();
    match (1..=255).contains(&text.chars().count()) && !text.contains(['\n', '\t']) {
        true => Ok(text),
        false => Err(invalid("`title` is one line of 1 to 255 characters")),
    }
}

fn account(id: &str) -> Res<Value> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_');
    match !id.is_empty() && id.len() <= 128 && id.chars().all(plain) {
        true => Ok(json!({ "accountId": id })),
        false => Err(invalid(
            "a person is named by the account id from atlassian::jira::users::find",
        )),
    }
}

fn day(text: &str) -> Res<Value> {
    let holds = text.len() == 10
        && text.char_indices().all(|(at, c)| match at {
            4 | 7 => c == '-',
            _ => c.is_ascii_digit(),
        });
    holds
        .then(|| json!(text))
        .ok_or_else(|| invalid("a day is written as 2027-01-31"))
}

fn labels(all: &[String]) -> Res<&[String]> {
    let holds = |label: &String| {
        !label.is_empty() && label.len() <= 255 && !label.contains(char::is_whitespace)
    };
    match all.iter().all(holds) {
        true => Ok(all),
        false => Err(invalid("a label is one word without a space")),
    }
}

/// Only the site's own: every other field has a place of its own here, and a comment never goes along unseen.
fn own_fields(fields: &OwnFields) -> Res<()> {
    let is_own = |id: &String| {
        id.strip_prefix("customfield_")
            .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
    };
    match fields.keys().all(is_own) {
        true => Ok(()),
        false => Err(invalid(
            "`fields` takes the site's own fields only, by ids such as customfield_10001",
        )),
    }
}

/// Fields of an issue by the names a call here gives them.
fn told(fields: &Value, names: &[&str]) -> Res<Map<String, Value>> {
    let mut told = Map::new();
    for name in names {
        // Left out isn't empty: Jira says null for that.
        let value = fields.get(*name).ok_or_else(|| {
            invalid(format!(
                "Jira doesn't show what `{name}` is now, so nothing was changed: this issue may not have that field"
            ))
        })?;
        let (name, value) = match *name {
            "summary" => ("title", json!(words(fields, "summary"))),
            "description" => ("description", json!(to_markdown(value))),
            "assignee" => ("assignee", json!(Person::read(value))),
            "priority" | "status" | "resolution" => (*name, json!(words(value, "name"))),
            "duedate" => ("due", value.clone()),
            other => (other, tidy(value)),
        };
        told.insert(name.to_owned(), value);
    }
    Ok(told)
}

/// A text that takes another's place takes with it what Markdown can't bring back. The call has to name that, so that
/// whoever is asked reads it.
fn says_what_it_loses<'a>(old: impl IntoIterator<Item = &'a Value>, said: &[String]) -> Res<()> {
    let lost: BTreeSet<&str> = old.into_iter().flat_map(not_in_markdown).collect();
    let unsaid = lost.iter().any(|what| !said.iter().any(|one| one == what));
    if !unsaid {
        return Ok(());
    }
    let all: Vec<&str> = lost.into_iter().collect();
    Err(Failure::new(
        codes::WOULD_LOSE,
        format!(
            "the text there now holds something the new one won't have, so nothing was changed. Add to it instead, or ask the person and say so with `loses`: {}",
            json!(all)
        ),
    ))
}

/// What the site's own fields hold now, where that is a text of Jira's own format.
fn own_texts<'a>(now: &'a Value, fields: &OwnFields) -> Vec<&'a Value> {
    let old = fields.keys().map(|id| &now[id.as_str()]);
    old.filter(|old| old["type"] == "doc").collect()
}

/// `old` with the blocks of `addition` behind its own.
fn with_more(old: &Value, addition: &Value) -> Res<Value> {
    if old.is_null() {
        return Ok(addition.clone());
    }
    let mut whole = old.clone();
    let (Some(blocks), Some(more)) = (
        whole["content"].as_array_mut(),
        addition["content"].as_array(),
    ) else {
        return Err(Failure::unreadable(
            "the description there now can't be read, so nothing was changed",
        ));
    };
    blocks.extend(more.iter().cloned());
    Ok(whole)
}

/// A value of the site's own field, without email addresses and addresses of Jira's API.
fn tidy(value: &Value) -> Value {
    match value {
        Value::String(text) => json!(plain_lines(text)),
        Value::Array(all) => all.iter().map(tidy).collect(),
        // A text of Jira's own format, which is also what Jira takes back. Through Markdown, so that nothing is in it but
        // what this worker knows.
        Value::Object(all) if all.get("type") == Some(&json!("doc")) => {
            let text = to_markdown(value);
            match to_adf(&text) {
                Ok(mut document) => {
                    document["content"] = tidy(&document["content"]);
                    document
                }
                Err(_) => json!(text),
            }
        }
        Value::Object(all) => {
            let private = ["emailAddress", "avatarUrls", "self", "iconUrl"];
            let kept = all
                .iter()
                .filter(|(name, _)| !private.contains(&name.as_str()));
            Value::Object(kept.map(|(name, one)| (name.clone(), tidy(one))).collect())
        }
        other => other.clone(),
    }
}

impl Jira<'_> {
    pub async fn create(&self, request: &CreateRequest) -> Res<Created> {
        own_fields(&request.fields)?;
        let kind = request.issue_kind.trim();
        let kind = match !kind.is_empty() && kind.chars().all(|c| c.is_ascii_digit()) {
            true => json!({ "id": kind }),
            false => json!({ "name": kind }),
        };
        let mut fields = json!({
            "project": { "key": project_key(&request.project)? },
            "issuetype": kind,
            "summary": title(&request.title)?,
        });
        if let Some(text) = &request.description {
            fields["description"] = to_adf(text)?;
        }
        if let Some(id) = &request.assignee {
            fields["assignee"] = account(id)?;
        }
        if let Some(name) = &request.priority {
            fields["priority"] = json!({ "name": name });
        }
        if !request.labels.is_empty() {
            fields["labels"] = json!(labels(&request.labels)?);
        }
        if let Some(due) = &request.due {
            fields["duedate"] = day(due)?;
        }
        if let Some(parent) = &request.parent {
            fields["parent"] = json!({ "key": self.own_key(parent)? });
        }
        for (id, value) in &request.fields {
            fields[id.as_str()] = value.clone();
        }
        let body = json!({ "fields": fields });
        let path = ["rest", "api", "3", "issue"];
        let made = self.change(Method::POST, &path, &body).await?;
        let key = exact(&made, "key").ok_or_else(Failure::outcome_unknown)?;
        Ok(Created {
            url: self.browse(&key),
            issue: self.issue(&key, 0).await.ok(),
            key,
        })
    }

    pub async fn update(&self, key: &str, request: &UpdateRequest) -> Res<Changed> {
        own_fields(&request.fields)?;
        let adds = !request.add_labels.is_empty() || !request.remove_labels.is_empty();
        if request.labels.is_some() && adds {
            return Err(invalid(
                "give `labels`, or `add_labels` and `remove_labels`, not both",
            ));
        }
        let mut fields = Map::new();
        if let Some(text) = &request.title {
            fields.insert("summary".into(), json!(title(text)?));
        }
        if let Some(text) = &request.description {
            fields.insert("description".into(), to_adf(text)?);
        }
        if request.description.is_some() && request.add_to_description.is_some() {
            return Err(invalid(
                "give `description` or `add_to_description`, not both",
            ));
        }
        let addition = request.add_to_description.as_deref();
        let addition = addition.map(to_adf).transpose()?;
        if addition.is_some() {
            // Its place is taken once the old one is read.
            fields.insert("description".into(), Value::Null);
        }
        if let Some(assignee) = &request.assignee {
            let whom = assignee.as_deref().map(account).transpose()?;
            fields.insert("assignee".into(), json!(whom));
        }
        if let Some(name) = &request.priority {
            fields.insert("priority".into(), json!({ "name": name }));
        }
        if let Some(due) = &request.due {
            let due = due.as_deref().map(day).transpose()?;
            fields.insert("duedate".into(), json!(due));
        }
        if let Some(all) = &request.labels {
            fields.insert("labels".into(), json!(labels(all)?));
        }
        for (id, value) in &request.fields {
            fields.insert(id.clone(), value.clone());
        }
        let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
        let mut body = json!({ "fields": fields });
        if adds {
            let add = labels(&request.add_labels)?
                .iter()
                .map(|one| json!({ "add": one }));
            let remove = labels(&request.remove_labels)?;
            let remove = remove.iter().map(|one| json!({ "remove": one }));
            body["update"] = json!({ "labels": add.chain(remove).collect::<Vec<_>>() });
            names.push("labels");
        }
        if names.is_empty() {
            return Err(invalid("say what to change"));
        }
        let now = self.now(key, &names).await?;
        let mut replaced = own_texts(&now, &request.fields);
        replaced.extend(request.description.is_some().then(|| &now["description"]));
        says_what_it_loses(replaced, &request.loses)?;
        if let Some(addition) = addition {
            body["fields"]["description"] = with_more(&now["description"], &addition)?;
        }
        let before = told(&now, &names)?;
        self.change(Method::PUT, &["rest", "api", "3", "issue", key], &body)
            .await?;
        Ok(Changed {
            url: self.browse(key),
            key: key.to_owned(),
            before,
        })
    }

    /// These fields of an issue as Jira has them now.
    async fn now(&self, key: &str, names: &[&str]) -> Res<Value> {
        let path = ["rest", "api", "3", "issue", key];
        let mut answer = self.read(&path, &[("fields", &names.join(","))]).await?;
        Ok(answer["fields"].take())
    }

    pub async fn transition(&self, key: &str, request: &TransitionRequest) -> Res<Changed> {
        own_fields(&request.fields)?;
        let comment = request.comment.as_deref().map(to_adf).transpose()?;
        if comment.is_some() {
            self.only_the_team_reads(key).await?;
        }
        let path = ["rest", "api", "3", "issue", key, "transitions"];
        let offered = self
            .read(&path, &[("expand", "transitions.fields")])
            .await?;
        let step = meant(&offered, request.to.trim())?;
        let id = exact(step, "id").ok_or_else(|| Failure::unreadable("Jira's step has no id"))?;
        self.has_what_it_needs(step, request)?;

        let mut fields = json!({});
        if let Some(name) = &request.resolution {
            fields["resolution"] = json!({ "name": name });
        }
        for (id, value) in &request.fields {
            fields[id.as_str()] = value.clone();
        }
        let mut body = json!({ "transition": { "id": id }, "fields": fields });
        if let Some(text) = comment {
            body["update"] = json!({ "comment": [{ "add": { "body": text } }] });
        }
        let mut names = vec!["status"];
        names.extend(request.resolution.is_some().then_some("resolution"));
        names.extend(request.fields.keys().map(String::as_str));
        let now = self.now(key, &names).await?;
        says_what_it_loses(own_texts(&now, &request.fields), &request.loses)?;
        let before = told(&now, &names)?;
        self.change(Method::POST, &path, &body).await?;
        Ok(Changed {
            url: self.browse(key),
            key: key.to_owned(),
            before,
        })
    }

    fn has_what_it_needs(&self, step: &Value, request: &TransitionRequest) -> Res<()> {
        for (id, field) in step["fields"].as_object().into_iter().flatten() {
            let is_given = match id.as_str() {
                "resolution" => request.resolution.is_some(),
                "comment" => request.comment.is_some(),
                id => request.fields.contains_key(id),
            };
            if is_given || field["required"] != true || field["hasDefaultValue"] == true {
                continue;
            }
            let name = words(field, "name").unwrap_or_else(|| id.clone());
            let choice = |one: &Value| words(one, "name").or_else(|| words(one, "value"));
            let choices = list(field, "allowedValues").filter_map(choice);
            let choices = match listed(choices.map(|one| quoted(&one))) {
                none if none.is_empty() => none,
                some => format!(". It takes: {some}"),
            };
            return Err(invalid(format!(
                "this step needs the field {} ({}){choices}",
                quoted(&name),
                clean(id)
            )));
        }
        Ok(())
    }

    pub async fn comment(&self, key: &str, request: &CommentRequest) -> Res<Comment> {
        let mut body = json!({ "body": comment_text(&request.text)? });
        if let Some(VisibleTo { kind, name }) = &request.visible_to {
            let kind = match kind {
                VisibleKind::Role => "role",
                VisibleKind::Group => "group",
            };
            if name.trim().is_empty() {
                return Err(invalid("`visible_to` needs the name of the role or group"));
            }
            body["visibility"] = json!({ "type": kind, "value": name });
        }
        self.only_the_team_reads(key).await?;
        let path = ["rest", "api", "3", "issue", key, "comment"];
        let made = self.change(Method::POST, &path, &body).await?;
        Comment::read(&made, to_markdown(&made["body"]), false).ok_or_else(Failure::outcome_unknown)
    }

    pub async fn change_comment(
        &self,
        key: &str,
        request: &CommentUpdateRequest,
    ) -> Res<CommentChanged> {
        let id = request.comment.trim();
        if !(1..=20).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(invalid("`comment` is the comment's id, a number"));
        }
        let mut body = json!({ "body": comment_text(&request.text)? });
        self.only_the_team_reads(key).await?;
        let path = ["rest", "api", "3", "issue", key, "comment", id];
        let now = self.read(&path, &[]).await?;
        let old = &now["body"];
        if !old.is_object() && !old.is_string() {
            return Err(Failure::unreadable(
                "Jira doesn't show this comment's text, so it wasn't changed",
            ));
        }
        says_what_it_loses([old], &request.loses)?;
        // Who may read it goes back with the change, or everybody could.
        if let Some(visibility) = now.get("visibility") {
            body["visibility"] = same_readers(visibility)?;
        }
        let before = Comment::read(&now, to_markdown(old), false)
            .ok_or_else(|| Failure::unreadable("Jira's answer has no comment in it"))?;
        self.change(Method::PUT, &path, &body).await?;
        Ok(CommentChanged {
            id: before.id.clone(),
            before,
        })
    }

    /// Asked right before each comment. Whatever isn't known to be the team's own is refused.
    async fn only_the_team_reads(&self, key: &str) -> Res<()> {
        let path = ["rest", "api", "3", "issue", key];
        let answer = self.read(&path, &[("fields", "project")]).await?;
        let kind = answer["fields"]["project"]["projectTypeKey"].as_str();
        match kind {
            Some(kind) if TEAM_PROJECTS.contains(&kind) => Ok(()),
            Some(_) => Err(Failure::new(
                codes::REFUSED,
                "this project isn't only the team's, so a customer could read the comment: the person writes it in Jira",
            )),
            None => Err(Failure::new(
                codes::REFUSED,
                "Jira doesn't say what kind of project this is, so a customer might read the comment: the person writes it in Jira",
            )),
        }
    }

    pub async fn add_to_sprint(&self, request: &SprintAddRequest) -> Res<SprintChanged> {
        if !(1..=MOST_IN_A_SPRINT_CALL).contains(&request.issues.len()) {
            return Err(invalid(format!(
                "`issues` has 1 to {MOST_IN_A_SPRINT_CALL} issues"
            )));
        }
        let keys = request.issues.iter().map(|issue| self.own_key(issue));
        let keys: Vec<String> = keys.collect::<Res<_>>()?;
        let mut before = BTreeMap::new();
        for key in &keys {
            let path = ["rest", "agile", "1.0", "issue", key.as_str()];
            let answer = self.read(&path, &[("fields", "sprint")]).await?;
            let sprint = answer["fields"].get("sprint").ok_or_else(|| {
                invalid(format!(
                    "Jira doesn't show which sprint {key} is in, so nothing was changed"
                ))
            })?;
            let was = match sprint["id"].as_u64() {
                Some(id) => Some(SprintBefore {
                    id,
                    name: words(sprint, "name").unwrap_or_default(),
                }),
                None if sprint.is_null() => None,
                None => {
                    return Err(Failure::unreadable(&format!(
                        "Jira doesn't say clearly which sprint {key} is in, so nothing was changed"
                    )));
                }
            };
            before.insert(key.clone(), was);
        }
        let id = request.sprint.to_string();
        let path = ["rest", "agile", "1.0", "sprint", id.as_str(), "issue"];
        self.change(Method::POST, &path, &json!({ "issues": keys }))
            .await?;
        Ok(SprintChanged {
            sprint: request.sprint,
            before,
        })
    }
}

fn comment_text(text: &str) -> Res<Value> {
    match text.trim().is_empty() {
        true => Err(invalid("a comment needs a text")),
        false => to_adf(text),
    }
}

fn same_readers(visibility: &Value) -> Res<Value> {
    let kind = visibility["type"]
        .as_str()
        .filter(|kind| ["role", "group"].contains(kind));
    let (value, identifier) = (
        visibility["value"].as_str(),
        visibility["identifier"].as_str(),
    );
    match (kind, value, identifier) {
        (Some("group"), _, Some(id)) => Ok(json!({ "type": "group", "identifier": id })),
        (Some(kind), Some(value), _) => Ok(json!({ "type": kind, "value": value })),
        _ => Err(Failure::unreadable(
            "Jira doesn't say clearly who may read this comment, so it wasn't changed",
        )),
    }
}

/// The one step a call means: by its id, its name, or the status it leads to, in this order. A number is an id and
/// nothing else, since a step can be named "31" too. Of several none is chosen for the person.
fn meant<'a>(offered: &'a Value, to: &str) -> Res<&'a Value> {
    let steps: Vec<&Value> = list(offered, "transitions").collect();
    let same = |one: Option<&str>| one.is_some_and(|one| one.to_lowercase() == to.to_lowercase());
    let found: Vec<&Value> = if !to.is_empty() && to.chars().all(|c| c.is_ascii_digit()) {
        let by_id = steps.iter().filter(|step| step["id"].as_str() == Some(to));
        by_id.copied().collect()
    } else {
        let by_name = steps.iter().filter(|step| same(step["name"].as_str()));
        let by_name: Vec<&Value> = by_name.copied().collect();
        match by_name.is_empty() {
            false => by_name,
            true => {
                let by_status = steps
                    .iter()
                    .filter(|step| same(step["to"]["name"].as_str()));
                by_status.copied().collect()
            }
        }
    };
    if let [one] = found.as_slice() {
        return Ok(one);
    }
    let (why, which) = match found.is_empty() {
        true => ("the issue can't take such a step now", &steps),
        false => ("several steps fit, so say which by its id", &found),
    };
    let line = |step: &&Value| {
        let id = exact(step, "id").unwrap_or_default();
        let name = words(step, "name").unwrap_or_default();
        let status = words(&step["to"], "name").unwrap_or_default();
        format!("{id} {} to {}", quoted(&name), quoted(&status))
    };
    Err(invalid(match which.is_empty() {
        true => "this account can't move the issue now".to_owned(),
        false => format!("{why}. There are: {}", listed(which.iter().map(line))),
    }))
}
