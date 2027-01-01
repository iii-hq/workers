//! What the signed-in account can do with an item now: only what this worker
//! has a function for, and what blocks it.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::format::{Category, Item, Kind, MergeState};
use super::said::REACTIONS;
use crate::functions::{actions, comments, issue, people, pr, pulls, writes};
use crate::reads::facts::{self, Outcome, id};
use crate::reads::failed_log::{FAILED_LOG_ID, MOST_LINES};
use crate::reads::item::ItemResponse;
use crate::webhooks::issues;

/// Something that can be done, and with which call.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Action {
    /// `comment`, `review`, `approve`, `unapprove`, `merge`, `auto_merge`,
    /// `stop_auto_merge`, `leave_queue`, `ready`, `draft`, `update_branch`,
    /// `close`, `reopen`, `edit`, `labels`, `reviewers`, `assignees`,
    /// `milestone`, `react`, `revert`, `rerun` or `watch`; and with something in
    /// the conversation also `resolve` and `delete`, with a file `view_file`, and
    /// with a check `log` and `rerun_check`.
    /// For `watch` the page adds `watch_id` and `expires_at`, and observes first.
    pub action: String,
    /// This worker's function for it.
    pub function_id: String,
    /// The part of its input that is fixed. A merge has the commit and the
    /// branch that were read: when either moved, it is refused.
    pub input: Map<String, Value>,
    /// True when a page asks the person first, and only for what they saw.
    pub asks: bool,
    /// True for a merge that goes into the merge queue of its branch, which
    /// merges it later.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queues: Option<bool>,
    /// It exists, and cannot be done now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Blocked>,
    /// The names of what the first of `needs` can be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<Choice>>,
    /// What else goes into the input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<Vec<Need>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Blocked {
    /// For a person.
    pub why: String,
    /// GitHub's word for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// What else goes into the input with this one, and with no other.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<Vec<Need>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Need {
    /// The field of the input.
    pub field: String,
    pub name: String,
    pub required: bool,
    /// What it can be, when it is one of a few.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
    /// What goes there: a text when it is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<Of>,
    /// What is named there is taken away. Not there for the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removes: Option<bool>,
}

/// What a field takes that is no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    /// True or false.
    Boolean,
    Number,
    /// The `on` of a line, as it was read.
    Line,
    /// Several comments, each `{ on, body }`.
    LineComments,
    /// A list with the `id` of each, as github::items::choices has them for
    /// this item. So are `labels`, and `milestone` is one.
    People,
    Labels,
    /// The `id` of one.
    Milestone,
}

impl Action {
    pub(super) fn new(action: &str, function_id: &str) -> Self {
        Self {
            action: action.into(),
            function_id: function_id.into(),
            input: Map::new(),
            asks: false,
            queues: None,
            blocked: None,
            choices: None,
            needs: None,
        }
    }

    pub(super) fn with(mut self, input: Value) -> Self {
        if let Value::Object(input) = input {
            self.input.extend(input);
        }
        self
    }

    pub(super) fn asks(self) -> Self {
        self.asks_if(true)
    }

    pub(super) fn asks_if(mut self, when: bool) -> Self {
        self.asks = when;
        self
    }

    /// It cannot be done now, when there is something that keeps it.
    pub(super) fn blocked_by(mut self, by: Option<Blocked>) -> Self {
        self.blocked = by;
        self
    }

    pub(super) fn needs(mut self, field: &str, name: &str, required: bool) -> Self {
        let need = Need::new(field, name, required);
        self.needs.get_or_insert_default().push(need);
        self
    }

    /// What the last of `needs` can be.
    pub(super) fn values(mut self, all: &[(&str, &str)]) -> Self {
        if let Some(need) = self.needs.as_mut().and_then(|needs| needs.last_mut()) {
            need.values = Some(all.iter().map(|(id, _)| id.to_string()).collect());
        }
        self
    }

    /// The same for a field that takes no text.
    pub(super) fn takes(mut self, field: &str, name: &str, required: bool, of: Of) -> Self {
        let need = Need {
            of: Some(of),
            ..Need::new(field, name, required)
        };
        self.needs.get_or_insert_default().push(need);
        self
    }

    /// Only the choice `id` takes this one.
    fn needs_with(mut self, id: &str, need: Need) -> Self {
        let mut choices = self.choices.iter_mut().flatten();
        if let Some(choice) = choices.find(|choice| choice.id == id) {
            choice.needs.get_or_insert_default().push(need);
        }
        self
    }

    /// [`Self::takes`] for a field that takes away what it names.
    fn takes_away(self, field: &str, name: &str, of: Of) -> Self {
        let mut this = self.takes(field, name, false, of);
        if let Some(need) = this.needs.as_mut().and_then(|needs| needs.last_mut()) {
            need.removes = Some(true);
        }
        this
    }

    /// `field` is one of these, each an id and its name.
    fn one_of(self, field: &str, name: &str, required: bool, all: &[(&str, &str)]) -> Self {
        let mut this = self.needs(field, name, required).values(all);
        let choices = all.iter().map(|(id, name)| Choice {
            id: id.to_string(),
            name: name.to_string(),
            needs: None,
        });
        this.choices = Some(choices.collect());
        this
    }
}

impl Need {
    fn new(field: &str, name: &str, required: bool) -> Self {
        Self {
            field: field.into(),
            name: name.into(),
            required,
            values: None,
            of: None,
            removes: None,
        }
    }
}

impl Blocked {
    pub(super) fn new(why: &str) -> Self {
        Self {
            why: why.into(),
            name: None,
        }
    }
}

/// In an archived repository everything is only to be read.
pub(super) fn is_archived(node: &Value) -> bool {
    node["repository"]["isArchived"] == true
}

/// Why this account cannot write in the conversation. In a locked one only
/// those can who may moderate: `triage`.
pub(super) fn silenced(node: &Value, triage: bool) -> Option<Blocked> {
    let locked = node["locked"] == true && !triage;
    locked.then(|| Blocked::new("Its conversation is locked."))
}

/// Why it cannot give a review, or an answer in one. Several projects report
/// that GitHub refuses a second review while the first waits unsent; whether it
/// refuses an answer too is not known.
pub(super) fn no_review(node: &Value, triage: bool) -> Option<Blocked> {
    let unsent = node["unsent"]["totalCount"].as_u64().unwrap_or(0) > 0;
    let words = "A review of yours waits on GitHub. Send or discard it there first.";
    silenced(node, triage).or_else(|| unsent.then(|| Blocked::new(words)))
}

/// What GitHub says that is missing, and how the checks are. Which of them it
/// takes to go in is not read, so none is given as the reason.
fn missing(item: &Item, node: &Value) -> String {
    let checks = item.checks.as_ref();
    let failed = checks.map_or(0, |c| c.failed);
    let running = checks.map_or(0, |c| c.running);
    let review = match node["reviewDecision"].as_str() {
        Some("REVIEW_REQUIRED") => Some("A review is missing.".to_string()),
        Some("CHANGES_REQUESTED") => Some("Changes were asked for.".to_string()),
        _ => None,
    };
    let all = [
        review,
        (failed > 0).then(|| format!("{failed} of its checks failed.")),
        (running > 0).then(|| format!("Not done yet: {running} of its checks.")),
    ];
    let all: Vec<String> = all.into_iter().flatten().collect();
    if all.is_empty() {
        return "A rule of the branch it goes into is not met.".into();
    }
    all.join(" ")
}

/// Why it cannot go in now, in words.
fn blocked(item: &Item, node: &Value) -> Option<Blocked> {
    let merge = item.merge.as_ref()?;
    let name = merge.name.as_deref().unwrap_or_default();
    let why = match (merge.state, name) {
        (MergeState::Ready, _) => return None,
        (MergeState::Conflict, _) => "It has conflicts with the branch it goes into.".to_string(),
        (MergeState::Unknown, _) => "GitHub is still working out whether it can go in.".into(),
        (_, "queued") => "It waits in the merge queue.".into(),
        (_, "behind") => "Its branch has to be brought up to date first.".into(),
        _ if item.state.category == Category::Draft => "It is a draft.".into(),
        _ => missing(item, node),
    };
    Some(Blocked {
        why,
        name: merge.name.clone(),
    })
}

/// `repo`: as the worker's functions take it, with the host where it needs one.
pub(super) fn can(
    repo: &str,
    number: u64,
    item: &Item,
    node: &Value,
    read: &ItemResponse,
) -> Vec<Action> {
    if is_archived(node) {
        return Vec::new();
    }
    let this = json!({ "repo": repo, "number": number });
    let to = |action: &str, id: &str| Action::new(action, id).with(this.clone());
    let (mut all, watch) = match item.kind {
        Kind::PullRequest => (on_pull(&to, repo, item, node, read), "github::pr::watch"),
        Kind::Issue => (on_issue(&to, node, read), issues::WATCH_ID),
    };
    let is_done = matches!(item.state.category, Category::Merged | Category::Closed);
    // A watch follows what is on gh's own host, which `repo` does not name.
    if !is_done && repo.matches('/').count() == 1 {
        all.push(to("watch", watch));
    }
    all
}

type To<'a> = dyn Fn(&str, &str) -> Action + 'a;

fn on_pull(to: &To, repo: &str, item: &Item, node: &Value, read: &ItemResponse) -> Vec<Action> {
    let silenced = silenced(node, read.can.triage);
    let comment = to("comment", pr::COMMENT_ID).needs("body", "Comment", true);
    let mut all = vec![comment.blocked_by(silenced.clone())];
    let (Some(pull), Some(branch)) = (&read.pull, &item.branch) else {
        return all;
    };
    let (can, open) = (&read.can, read.card.state == "OPEN");
    // GitHub merges it by itself once nothing is missing any more.
    let auto = pull.auto_method.is_some();
    let no_review = no_review(node, read.can.triage);
    // What is sent is about the commit that was read.
    let seen = json!({ "commit_sha": branch.head_sha });
    if open {
        let events: &[(&str, &str)] = if can.review {
            &[
                ("comment", "Comment"),
                ("request-changes", "Ask for changes"),
            ]
        } else {
            &[("comment", "Comment")]
        };
        let review = to("review", pr::REVIEW_ID).with(seen.clone());
        let review = review.one_of("event", "What it comes to", true, events);
        // Comments on lines need no other word, and nothing else goes without.
        let review = review.needs_with("comment", Need::new("body", "Review", false));
        let review = review.needs_with("request-changes", Need::new("body", "Review", true));
        let review = review.takes("comments", "Comments on lines", false, Of::LineComments);
        all.push(review.blocked_by(no_review.clone()));
    }
    if can.review {
        let approve = to("approve", pr::REVIEW_ID).with(seen);
        let approve = approve.with(json!({ "event": "approve" }));
        let approve = approve.needs("body", "Review", false);
        let approve = approve.takes("comments", "Comments on lines", false, Of::LineComments);
        // It can be the last thing that auto-merge waits for.
        all.push(approve.blocked_by(no_review).asks_if(auto));
    }
    if let Some(mine) = pull.my_review.as_ref().filter(|r| r.approved && can.write) {
        let undo = to("unapprove", writes::DISMISS_ID).with(json!({ "review_id": mine.id }));
        all.push(undo.needs("message", "Why", true));
    }
    let methods: Vec<(&str, &str)> = pull
        .methods
        .iter()
        .map(|method| match method.as_str() {
            "squash" => ("squash", "Squash and merge"),
            "rebase" => ("rebase", "Rebase and merge"),
            _ => ("merge", "Create a merge commit"),
        })
        .collect();
    let seen = json!({ "head_sha": branch.head_sha, "base": branch.base });
    let merge = |action: &str| {
        let merge = to(action, pr::MERGE_ID).with(seen.clone()).asks();
        let mut merge = merge.one_of("method", "How", true, &methods);
        merge.queues = pull.queue.then_some(true);
        // A rebase makes no commit of its own, and a merge queue writes its own
        // message.
        for method in ["squash", "merge"].iter().filter(|_| !pull.queue) {
            let title = "First line of the message";
            merge = merge.needs_with(method, Need::new("commit_title", title, false));
            let rest = Need::new("commit_body", "Rest of the message", false);
            merge = merge.needs_with(method, rest);
        }
        merge
    };
    let may_write = can.write || read.card.author.is(&read.viewer.login);
    // GitHub takes no auto-merge for a draft.
    let draft = item.state.category == Category::Draft;
    let is_ready = item
        .merge
        .as_ref()
        .is_some_and(|m| m.state == MergeState::Ready);
    if can.merge {
        all.push(merge("merge").blocked_by(blocked(item, node)));
    }
    if auto {
        if may_write {
            all.push(to("stop_auto_merge", writes::DISABLE_AUTO_ID));
        }
    } else if can.auto_merge && !draft && !pull.in_queue && !is_ready {
        // With nothing to wait for, gh would merge at once.
        all.push(merge("auto_merge").with(json!({ "auto": true })));
    }
    if pull.in_queue && can.write {
        all.push(to("leave_queue", pulls::LEAVE_ID));
    }
    // With auto-merge on, each of these two can be the last thing that it waits
    // for, and then GitHub merges.
    if open && may_write {
        let ready = |action: &str| to(action, writes::READY_ID);
        all.push(if draft {
            ready("ready").asks_if(auto)
        } else {
            ready("draft").with(json!({ "undo": true }))
        });
    }
    if open && node["viewerCanUpdateBranch"] == true {
        let conflict = item.merge.as_ref();
        let conflict = conflict.is_some_and(|m| m.state == MergeState::Conflict);
        let update = to("update_branch", pulls::UPDATE_ID).asks_if(auto);
        let update = update.with(json!({ "head_sha": branch.head_sha }));
        all.push(update.blocked_by(blocked(item, node).filter(|_| conflict)));
    }
    // Why goes into the conversation.
    let turn = |action: &str, id: &str| match &silenced {
        Some(_) => to(action, id),
        None => to(action, id).needs("comment", "Why", false),
    };
    if can.close {
        all.push(turn("close", pulls::CLOSE_ID));
    }
    if can.reopen {
        all.push(turn("reopen", pulls::REOPEN_ID));
    }
    if node["viewerCanUpdate"] == true {
        all.push(edit(to("edit", pr::EDIT_ID), read));
    }
    if can.triage {
        all.push(labels(to("labels", pr::EDIT_ID)));
        if open {
            let ask = to("reviewers", people::REVIEWERS_ID);
            let ask = ask.takes("add", "Whom to ask for a review", false, Of::People);
            all.push(ask.takes_away("remove", "Whom not to ask any more", Of::People));
        }
        all.push(assignees(to("assignees", pr::EDIT_ID)));
        all.push(milestone(to("milestone", pr::EDIT_ID)));
    }
    all.extend(react(to, read, silenced));
    if read.card.state == "MERGED" && can.write {
        all.push(to("revert", writes::REVERT_ID).asks());
    }
    if can.write {
        // A run can deploy, and nothing says so before it does.
        let mut runs: Vec<u64> = Vec::new();
        for check in &pull.checks {
            let failed = matches!(check.outcome, Outcome::Failed | Outcome::Cancelled);
            let run = check.run_id.filter(|id| failed && !runs.contains(id));
            runs.extend(run);
        }
        all.extend(runs.into_iter().map(|run| {
            let input = json!({ "repo": repo, "run_id": run, "failed": true });
            Action::new("rerun", actions::RUN_RERUN_ID)
                .with(input)
                .asks()
                .blocked_by(goes_on(&pull.checks, run))
        }));
    }
    all
}

/// Why nothing of this run can be started again now. Several projects report that
/// GitHub refuses it while the run goes.
fn goes_on(checks: &[facts::Check], run: u64) -> Option<Blocked> {
    let mut checks = checks.iter().filter(|c| c.run_id == Some(run));
    let goes = checks.any(|c| c.outcome == Outcome::Running);
    goes.then(|| Blocked::new("Other jobs of this run are not done yet."))
}

/// What can be done with one `check` of the item: with a job of Actions that failed
/// or was cancelled, and with nothing else. The number of its check is the job's.
pub(super) fn on_check(
    repo: &str,
    node: &Value,
    check: &Value,
    read: &ItemResponse,
) -> Option<Vec<Action>> {
    let job = id(&check["databaseId"])?;
    let this = facts::check(check);
    let run = this.run_id?;
    // What a job reports as a check of its own is of the same run, and no job.
    let address = format!("/actions/runs/{run}/job/{job}");
    let is_job = this.link.is_some_and(|link| link.ends_with(&address));
    if !is_job || is_archived(node) {
        return None;
    }
    let to = |action: &str, function: &str| {
        Action::new(action, function).with(json!({ "repo": repo, "job_id": job }))
    };
    let mut all = Vec::new();
    if this.outcome == Outcome::Failed {
        all.push(to("log", FAILED_LOG_ID).with(json!({ "lines": MOST_LINES })));
    }
    if read.can.write && matches!(this.outcome, Outcome::Failed | Outcome::Cancelled) {
        // A job can deploy, and nothing says so before it does.
        let again = to("rerun_check", actions::RUN_RERUN_ID).asks();
        all.push(again.blocked_by(goes_on(&read.pull.as_ref()?.checks, run)));
    }
    (!all.is_empty()).then_some(all)
}

/// The function replaces the whole text. When only the start of it was read,
/// nothing here may offer to send that back.
fn edit(edit: Action, read: &ItemResponse) -> Action {
    let edit = edit.needs("title", "Title", false);
    if read.cut {
        return edit;
    }
    // Somebody else may write there meanwhile.
    let edit = edit.with(json!({ "was": read.body }));
    edit.needs("body", "Description", false)
}

fn labels(edit: Action) -> Action {
    let edit = edit.takes("add_labels", "Labels to add", false, Of::Labels);
    edit.takes_away("remove_labels", "Labels to take away", Of::Labels)
}

fn assignees(edit: Action) -> Action {
    let edit = edit.takes("add_assignees", "People to add", false, Of::People);
    edit.takes_away("remove_assignees", "People to take away", Of::People)
}

fn milestone(edit: Action) -> Action {
    let edit = edit.takes("milestone", "Milestone", false, Of::Milestone);
    let out = "Take it out of its milestone";
    edit.takes_away("remove_milestone", out, Of::Boolean)
}

/// To the item itself. Those to a comment are with the comment.
fn react(to: &To, read: &ItemResponse, silenced: Option<Blocked>) -> Option<Action> {
    let this = json!({ "node_id": read.node_id.as_deref()? });
    let react = to("react", comments::REACT_ID).with(this);
    let react = react.one_of("reaction", "Reaction", true, &REACTIONS);
    let react = react.takes("on", "Give it, or take it back", true, Of::Boolean);
    Some(react.blocked_by(silenced))
}

fn on_issue(to: &To, node: &Value, read: &ItemResponse) -> Vec<Action> {
    let can = &read.can;
    let silenced = silenced(node, read.can.triage);
    let comment = to("comment", issue::COMMENT_ID).needs("body", "Comment", true);
    let mut all = vec![comment.blocked_by(silenced.clone())];
    if can.close {
        let reasons = [
            ("completed", "Done"),
            ("not-planned", "Not planned"),
            ("duplicate", "A duplicate"),
        ];
        let close = to("close", issue::CLOSE_ID).one_of("reason", "Why", false, &reasons);
        let repeats = Need {
            of: Some(Of::Number),
            ..Need::new("duplicate_of", "Number of the issue it repeats", true)
        };
        all.push(close.needs_with("duplicate", repeats));
    }
    if can.reopen {
        all.push(to("reopen", issue::REOPEN_ID));
    }
    if node["viewerCanUpdate"] == true {
        all.push(edit(to("edit", issue::EDIT_ID), read));
    }
    if can.triage {
        all.push(labels(to("labels", issue::EDIT_ID)));
        all.push(assignees(to("assignees", issue::EDIT_ID)));
        all.push(milestone(to("milestone", issue::EDIT_ID)));
    }
    all.extend(react(to, read, silenced));
    all
}
