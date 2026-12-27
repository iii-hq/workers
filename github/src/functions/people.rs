//! Who an issue or a pull request is assigned to, and who is asked for a review.
//!
//! gh sends the whole list of either on github.com, also when it is told to add
//! one, and so takes away whom somebody else added meanwhile. These add and take
//! off only those the call names, through REST.

use std::collections::BTreeSet;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::comments::same;
use super::steps::{adding, after, unsent};
use super::writes::{printed, send};
use super::{OK, TextResponse, argv, expect_ok, issue, pr, push_each};
use crate::config::Config;
use crate::gh;
use crate::reads::gh::{Repo, failure, push_host, rest};
use crate::repo;

pub const REVIEWERS_ID: &str = "github::pr::reviewers";
pub const REVIEWERS_DESC: &str = "Ask people and teams to review a pull request, or no longer ask them. Somebody who reviewed it already is asked again. Only those named are touched. Answers who is asked now.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewersRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// Whom to ask: logins, and teams of the repository's organization as
    /// "org/team". GitHub tells each of them.
    pub add: Option<Vec<String>>,
    /// Whom not to ask any more. What they wrote stays.
    pub remove: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewersResponse {
    /// Everybody whose review is asked for now: logins, and teams as
    /// "org/team".
    pub asked: Vec<String>,
    /// Who was named and is not as the call wanted it: GitHub refuses none of
    /// them. A team can have its members asked in its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// True when it was so already and nothing was written.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
}

/// Those a pull request waits for, as [`ReviewersResponse`] names them. A
/// team that reviews is always one of the repository's owner.
fn asked(pull: &Value, owner: &str) -> Vec<String> {
    let names = |list: &str, name: &str| -> Vec<String> {
        let all = pull[list].as_array().into_iter().flatten();
        all.filter_map(|one| one[name].as_str().map(str::to_string))
            .collect()
    };
    let mut found = names("requested_reviewers", "login");
    let teams = names("requested_teams", "slug");
    found.extend(teams.iter().map(|team| format!("{owner}/{team}")));
    found
}

/// REST takes the people and the teams apart, and a team without its owner.
fn body(names: &[String]) -> Value {
    let (teams, people): (Vec<&str>, Vec<&str>) = names
        .iter()
        .map(String::as_str)
        .partition(|name| name.contains('/'));
    let teams: Vec<&str> = teams
        .into_iter()
        .filter_map(|team| team.rsplit('/').next())
        .collect();
    json!({ "reviewers": people, "team_reviewers": teams })
}

/// REST takes a team by its name alone, and would ask the one of that name in
/// this organization for one of another.
fn named_well(r: &ReviewersRequest, owner: &str) -> Result<(), Error> {
    let refused = |why: String| failure("invalid_reviewer", format!("{why} Nothing was sent."));
    let none = Vec::new();
    let remove = r.remove.as_ref().unwrap_or(&none);
    for name in r.add.iter().flatten().chain(remove) {
        let ours = match name.split_once('/') {
            Some((org, team)) => org.eq_ignore_ascii_case(owner) && !team.contains('/'),
            None => true,
        };
        if !ours {
            return Err(refused(format!(
                "Only a team of {owner} can review there, as \"{owner}/team\"."
            )));
        }
    }
    if r.add.iter().flatten().any(|name| has(remove, name)) {
        return Err(refused("Somebody is in both `add` and `remove`.".into()));
    }
    Ok(())
}

pub(crate) async fn reviewers(
    cfg: &Config,
    r: &ReviewersRequest,
) -> Result<ReviewersResponse, Error> {
    let repo = Repo::from(&r.repo);
    named_well(r, &repo.owner)?;
    let pull = repo.path(&format!("pulls/{}", r.number));
    let before = asked(
        &rest(cfg, repo.host.as_deref(), &pull)
            .await
            .map_err(unsent)?,
        &repo.owner,
    );
    let named = |list: &Option<Vec<String>>, there: bool| -> Vec<String> {
        let all = list.iter().flatten();
        all.filter(|name| has(&before, name) == there)
            .cloned()
            .collect()
    };
    let (new, gone) = (named(&r.add, false), named(&r.remove, true));
    if new.is_empty() && gone.is_empty() {
        return Ok(ReviewersResponse {
            asked: before,
            note: None,
            unchanged: true,
        });
    }
    let mut now = before;
    if !new.is_empty() {
        let asked = ask_for(cfg, &repo, r.number, ("POST", &new)).await;
        now = asked.map_err(|error| {
            if gone.is_empty() {
                error
            } else {
                adding(error, "Nobody was let off.")
            }
        })?;
    }
    if !gone.is_empty() {
        let taken = ask_for(cfg, &repo, r.number, ("DELETE", &gone)).await;
        let done = format!("The review of {} is asked for", new.join(", "));
        let done = (!new.is_empty()).then_some(done);
        let step = format!("no longer asking {}", gone.join(", "));
        now = taken.map_err(|error| after(done.as_deref(), &step, error))?;
    }
    Ok(ReviewersResponse {
        note: passed_over(&now, &new, &gone),
        asked: now,
        unchanged: false,
    })
}

/// Whom GitHub's answer has otherwise than the call wanted.
fn passed_over(now: &[String], new: &[String], gone: &[String]) -> Option<String> {
    let of = |names: &[String], there: bool| -> Vec<String> {
        let left = names.iter().filter(|name| has(now, name) == there);
        left.cloned().collect()
    };
    let (missing, still) = (of(new, false), of(gone, true));
    let all = [
        ("Not among those asked now", missing),
        ("Still asked", still),
    ];
    let all = all.iter().filter(|(_, names)| !names.is_empty());
    let all: Vec<String> = all
        .map(|(what, names)| format!("{what}: {}.", names.join(", ")))
        .collect();
    (!all.is_empty()).then(|| all.join(" "))
}

/// Asks them or lets them off. Answers who is asked afterwards.
async fn ask_for(
    cfg: &Config,
    repo: &Repo,
    number: u64,
    (method, names): (&str, &[String]),
) -> Result<Vec<String>, Error> {
    let path = format!("pulls/{number}/requested_reviewers");
    let answer = send(cfg, repo, (method, &path), &body(names), ".").await?;
    let pull: Value = serde_json::from_str(&answer).unwrap_or_default();
    Ok(asked(&pull, &repo.owner))
}

/// What an edit is asked for, of an issue or of a pull request.
pub(crate) struct Edit<'a> {
    pub id: &'static str,
    pub repo: &'a repo::Repo,
    pub number: u64,
    /// The text that was read, when a new one takes its place.
    pub was: Option<&'a str>,
    /// All but the people, as gh takes it.
    pub args: Vec<String>,
    pub add: &'a Option<Vec<String>>,
    pub remove: &'a Option<Vec<String>>,
}

/// Five parts of its argv name the item; what is after them changes it.
const NAMED: usize = 5;

/// `github::issue::edit`: gh does all but the people.
pub(crate) async fn edit_issue(
    cfg: &Config,
    r: &issue::EditRequest,
) -> Result<TextResponse, Error> {
    let asked = Edit {
        id: issue::EDIT_ID,
        repo: &r.repo,
        number: r.number,
        was: r.was.as_deref().filter(|_| r.body.is_some()),
        args: issue::edit_but_people(r),
        add: &r.add_assignees,
        remove: &r.remove_assignees,
    };
    edit(cfg, asked).await
}

/// `github::pr::edit`, the same way.
pub(crate) async fn edit_pull(cfg: &Config, r: &pr::EditRequest) -> Result<TextResponse, Error> {
    let asked = Edit {
        id: pr::EDIT_ID,
        repo: &r.repo,
        number: r.number,
        was: r.was.as_deref().filter(|_| r.body.is_some()),
        args: pr::edit_but_people(r),
        add: &r.add_assignees,
        remove: &r.remove_assignees,
    };
    edit(cfg, asked).await
}

/// Labels go in requests of their own, beside the one for the rest: one of
/// them can fail alone, and gh says nothing of the others.
fn is_several(args: &[String]) -> bool {
    let flags = args.iter().skip(NAMED).filter(|arg| arg.starts_with("--"));
    let flags: BTreeSet<&String> = flags.collect();
    flags.len() > 1 && flags.iter().any(|flag| flag.ends_with("-label"))
}

pub(crate) async fn edit(cfg: &Config, asked: Edit<'_>) -> Result<TextResponse, Error> {
    let repo = Repo::from(asked.repo);
    let mut args = asked.args;
    // Who `@copilot` is, only gh knows. Those it still sends its own way.
    let split = |names: &Option<Vec<String>>| -> (Vec<String>, Vec<String>) {
        let all = names.iter().flatten().cloned();
        all.partition(|name| name.starts_with('@') && name != "@me")
    };
    let (special, mut new) = split(asked.add);
    push_each(&mut args, "--add-assignee", &Some(special));
    let (special, mut gone) = split(asked.remove);
    push_each(&mut args, "--remove-assignee", &Some(special));
    // Before anything is written: this can fail too.
    if new.iter().chain(&gone).any(|name| name == "@me") {
        let me = signed_in(cfg, &repo).await.map_err(unsent)?;
        for name in new.iter_mut().chain(gone.iter_mut()) {
            if name.as_str() == "@me" {
                name.clone_from(&me);
            }
        }
    }
    let name = format!("{}#{}", repo.full(), asked.number);
    if let Some(was) = asked.was {
        still_says(cfg, &repo, asked.number, was).await?;
    }
    let mut done = None;
    // What is on GitHub when the next step fails.
    let mut before: Option<String> = None;
    if args.len() > NAMED || (new.is_empty() && gone.is_empty()) {
        let out = gh::run(cfg, &args, None, None).await.map_err(Error::from)?;
        let out = expect_ok(asked.id, out, OK).map_err(|error| {
            if is_several(&args) {
                adding(error, "Some of it may be done: read it first.")
            } else {
                error
            }
        })?;
        done = Some(TextResponse::of(&out));
        before = Some(format!("{name} is changed"));
    }
    if !new.is_empty() {
        let assigned = assign(cfg, &repo, asked.number, ("POST", &new)).await;
        let url = assigned.map_err(|error| {
            let error = after(before.as_deref(), "assigning people", error);
            if gone.is_empty() {
                error
            } else {
                adding(error, "Nobody was taken off.")
            }
        })?;
        done = done.or_else(|| Some(TextResponse::printed(url)));
        before = Some(format!(
            "{name} is changed, and {} assigned",
            new.join(", ")
        ));
    }
    if !gone.is_empty() {
        let off = assign(cfg, &repo, asked.number, ("DELETE", &gone)).await;
        let url = off.map_err(|error| after(before.as_deref(), "taking people off", error))?;
        done = done.or_else(|| Some(TextResponse::printed(url)));
    }
    Ok(done.unwrap_or_default())
}

/// A new description replaces all of the old one, also what somebody else wrote
/// there meanwhile. A pull request is an issue too.
async fn still_says(cfg: &Config, repo: &Repo, number: u64, was: &str) -> Result<(), Error> {
    let path = repo.path(&format!("issues/{number}"));
    let now = rest(cfg, repo.host.as_deref(), &path)
        .await
        .map_err(unsent)?;
    if same(now["body"].as_str().unwrap_or_default(), was) {
        return Ok(());
    }
    let why = format!(
        "The description of {}#{number} says something else than `was`. Nothing was written. Read it again.",
        repo.full()
    );
    Err(failure("changed", why))
}

/// Who `@me` is.
async fn signed_in(cfg: &Config, repo: &Repo) -> Result<String, Error> {
    let mut args = argv(["api", "user", "--jq", ".login"]);
    push_host(&mut args, repo.host.as_deref());
    printed(cfg, &args, None).await
}

fn has(list: &[String], one: &str) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(one))
}

/// Answers the item's address.
async fn assign(
    cfg: &Config,
    repo: &Repo,
    number: u64,
    (method, logins): (&str, &[String]),
) -> Result<String, Error> {
    let path = format!("issues/{number}/assignees");
    let body = json!({ "assignees": logins });
    let answer = send(cfg, repo, (method, &path), &body, ".").await?;
    let item: Value = serde_json::from_str(&answer).unwrap_or_default();
    if let Some(now) = item["assignees"].as_array() {
        // GitHub passes over whom it can't assign, and everybody when the
        // login has no such right, without a word.
        let now: Vec<String> = now
            .iter()
            .filter_map(|one| one["login"].as_str().map(str::to_string))
            .collect();
        let adds = method == "POST";
        let left = logins.iter().filter(|name| has(&now, name) != adds);
        let left: Vec<&str> = left.map(String::as_str).collect();
        if !left.is_empty() {
            let (what, others) = if adds {
                ("did not assign", "The others to assign are assigned.")
            } else {
                ("did not take off", "The others to take off are off.")
            };
            let mut why = format!(
                "GitHub {what} {}: this login may not do it, or they can't be assigned there.",
                left.join(", ")
            );
            if left.len() < logins.len() {
                why = format!("{why} {others}");
            }
            return Err(failure("not_assigned", why));
        }
    }
    Ok(item["html_url"].as_str().unwrap_or_default().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_an_owner_is_a_team() {
        assert_eq!(
            body(&["leo".into(), "acme/web".into()]),
            json!({ "reviewers": ["leo"], "team_reviewers": ["web"] })
        );
        // GitHub wants the people named, also when there are none.
        assert_eq!(
            body(&["acme/web".into()]),
            json!({ "reviewers": [], "team_reviewers": ["web"] })
        );
        let pull = json!({
            "requested_reviewers": [{ "login": "Leo" }], "requested_teams": [{ "slug": "web" }]
        });
        let now = asked(&pull, "acme");
        assert_eq!(now, ["Leo", "acme/web"]);
        assert!(has(&now, "leo") && has(&now, "Acme/Web") && !has(&now, "web"));
    }

    #[test]
    fn a_team_is_one_of_the_repositorys_owner() {
        let check = |add: Value, remove: Value| {
            let r = json!({ "repo": "acme/shop", "number": 7, "add": add, "remove": remove });
            named_well(&serde_json::from_value(r).unwrap(), "acme")
        };
        assert!(check(json!(["leo", "Acme/web"]), json!(null)).is_ok());
        for (add, remove) in [
            (json!(["acme-labs/web"]), json!(null)),
            (json!(["acme/b/web"]), json!(null)),
            (json!(["/web"]), json!(null)),
            (json!(null), json!(["acme-labs/web"])),
            (json!(["leo"]), json!(["Leo"])),
        ] {
            let Err(Error::Remote { code, message, .. }) = check(add, remove) else {
                panic!("it was taken");
            };
            assert_eq!(code, "invalid_reviewer");
            assert!(message.ends_with("Nothing was sent."), "{message}");
        }
    }

    #[test]
    fn whom_github_passes_over_is_named() {
        let all = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        let (now, new, gone) = (
            all(&["Leo", "ana"]),
            all(&["leo", "acme/web"]),
            all(&["ana"]),
        );
        assert_eq!(
            passed_over(&now, &new, &gone).as_deref(),
            Some("Not among those asked now: acme/web. Still asked: ana.")
        );
        assert_eq!(passed_over(&now, &all(&["leo"]), &[]), None);
    }

    #[test]
    fn an_edit_moves_the_milestone_and_leaves_the_people_to_others() {
        let r: pr::EditRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "milestone": "2.4", "add_assignees": ["leo"]
        }))
        .unwrap();
        assert_eq!(pr::edit_but_people(&r)[5..], ["--milestone", "2.4"]);
        assert_eq!(pr::edit_args(&r)[7..], ["--add-assignee", "leo"]);
        let r: pr::EditRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7, "remove_milestone": true }))
                .unwrap();
        assert_eq!(pr::edit_args(&r)[5..], ["--remove-milestone"]);
    }

    #[test]
    fn an_edit_with_labels_and_more_can_end_half_way() {
        let of = |more: Value| {
            let mut asked = json!({ "repo": "o/r", "number": 7 });
            let more = more.as_object().unwrap().clone();
            asked.as_object_mut().unwrap().extend(more);
            let r: issue::EditRequest = serde_json::from_value(asked).unwrap();
            is_several(&issue::edit_but_people(&r))
        };
        assert!(of(json!({ "add_labels": ["bug"], "milestone": "2.5" })));
        assert!(of(
            json!({ "add_labels": ["bug"], "remove_labels": ["ui"] })
        ));
        assert!(!of(json!({ "add_labels": ["bug", "ui"] })));
        // One request for both.
        assert!(!of(json!({ "title": "Again", "milestone": "2.5" })));
    }
}
