//! What the signed-in account did itself is no news to it.
//!
//! GitHub moves a notification thread for the account's own comment, review,
//! close or force-push as for anybody's, about 20 seconds later, and nothing in
//! the list says who it was (tried in December 2026). So the worker reads what
//! was done in each thread that changed: its timeline, for a pull request the
//! comments in review threads, which the timeline can lack, and who opened it
//! when it looks new, which the timeline never says. That is one request for an
//! issue, two for a pull request and one more for a new one; a timeline longer
//! than a page takes one or two more.
//!
//! An event is left out only when all of that was done by the account, and only
//! when the look before was a few minutes ago. In doubt it is told: when a read
//! fails or brings too much, after a pause, while the login's hourly requests run
//! low, and after a plain push, for which GitHub names nobody.

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;

use super::ask::{Failure, get, no_list, stamp};
use super::place::Place;
use super::{AccountNotification, NotificationItem, NotificationType};
use crate::config::Config;

/// Threads looked into after one look, the newest first: enough for a few
/// minutes, and a bound for the requests.
const MOST: usize = 50;
const PER_PAGE: usize = 100;
/// GitHub notes who is mentioned in a text about when it notes the text.
const SAME_TEXT: TimeDelta = TimeDelta::seconds(5);
/// Only when, what and who: the texts stay with GitHub. An entry with several
/// comments is as many acts.
const TIMELINE: &str = r#"[.[] | (.comments[]? // null) as $c | {id: (.id // .sha // $c.id // "" | tostring), event: (.event // ""), at: (.created_at // .submitted_at // .committer.date // $c.created_at), who: ((.actor // .user // $c.user).login)}]"#;
/// A comment that waited in a review keeps the time it was drafted at in
/// `created_at`; `updated_at` is not before the review was sent. It is in the id
/// too, so that an edit is a change of its own.
const COMMENTS: &str = r#"[.[] | {id: "\(.id):\(.updated_at)", event: "line-commented", at: .updated_at, who: .user.login}]"#;
const OPENING: &str = r#"[{event: "opened", at: .created_at, who: .user.login}]"#;

/// One thing done in a pull request or issue.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Act {
    /// Empty where GitHub gives none.
    #[serde(default)]
    id: String,
    event: String,
    at: Option<DateTime<Utc>>,
    who: Option<String>,
}

impl Act {
    fn is_commit(&self) -> bool {
        self.event == "committed"
    }

    /// Whether it is a text, which can mention somebody.
    fn is_text(&self) -> bool {
        matches!(
            self.event.as_str(),
            "commented" | "reviewed" | "line-commented" | "opened"
        )
    }

    fn is_by(&self, login: &str) -> bool {
        let who = self.who.as_deref();
        who.is_some_and(|who| who.eq_ignore_ascii_case(login))
    }

    fn item(&self, thread: &str) -> Option<NotificationItem> {
        let at = self.at?;
        let id = if self.id.is_empty() {
            stamp(at)
        } else {
            self.id.clone()
        };
        Some(NotificationItem {
            event_id: format!("{thread}:{}:{id}", self.event),
            kind: self.event.clone(),
            at,
        })
    }
}

/// What was done after `after`: whether `login` did something, and what is not
/// known to be by `login`.
fn since<'a>(login: &str, acts: &'a [Act], after: DateTime<Utc>) -> (bool, Vec<&'a Act>) {
    let forced = acts
        .iter()
        .filter(|act| act.event == "head_ref_force_pushed" && act.is_by(login))
        .filter_map(|act| act.at)
        .max();
    let (own, mut others): (Vec<&Act>, Vec<&Act>) = acts
        .iter()
        .filter(|act| act.at > Some(after))
        // GitHub names the one who was mentioned here, not who did it.
        .filter(|act| !matches!(act.event.as_str(), "mentioned" | "subscribed"))
        // A commit has no login. One that a force-push brought came with it.
        .filter(|act| !act.is_commit() || act.at > forced)
        .partition(|act| act.is_by(login));
    if others.is_empty() {
        // Somebody named `login`. Written anew that is an act of its own, but an
        // edit is nowhere else. In a text of its own the account named itself.
        let wrote = |at: Option<DateTime<Utc>>| {
            let mut texts = own.iter().filter(|act| act.is_text());
            texts.any(|act| {
                let both = act.at.zip(at);
                both.is_some_and(|(a, b)| (a - b).abs() <= SAME_TEXT)
            })
        };
        let named = |act: &&Act| act.event == "mentioned" && act.is_by(login) && !wrote(act.at);
        let new = acts.iter().filter(|act| act.at > Some(after));
        others.extend(new.filter(named));
    }
    (!own.is_empty(), others)
}

/// Whether the timeline goes back to `after`. A commit says nothing about
/// that: its time is its own.
fn reaches(acts: &[Act], after: DateTime<Utc>) -> bool {
    let mut dated = acts.iter().filter(|act| !act.is_commit());
    dated.any(|act| act.at.is_some_and(|at| at <= after))
}

/// GitHub, for as long as enough of the login's hourly requests is left.
struct Reads<'a> {
    cfg: &'a Config,
    /// As [`Page::runs_low`](super::ask::Page::runs_low), by the last answer.
    low: bool,
}

/// What a read brings, and which is its last page.
async fn read(reads: &mut Reads<'_>, path: &str, filter: &str) -> Result<(Vec<Act>, u64), Failure> {
    let answer = get(reads.cfg, path, &["--jq", filter]).await?;
    reads.low = answer.runs_low();
    let acts = serde_json::from_str(answer.body.trim()).map_err(|e| no_list(&e))?;
    Ok((acts, answer.last_page()))
}

/// The timeline of `thing` back to `after`. `None` when that is too far.
async fn timeline(
    reads: &mut Reads<'_>,
    thing: &str,
    after: DateTime<Utc>,
) -> Result<Option<Vec<Act>>, Failure> {
    let page = |number: u64| format!("{thing}/timeline?per_page={PER_PAGE}&page={number}");
    let (mut acts, last) = read(reads, &page(1), TIMELINE).await?;
    if last == 2 {
        acts.extend(read(reads, &page(2), TIMELINE).await?.0);
    } else if last > 2 {
        acts = read(reads, &page(last), TIMELINE).await?.0;
        if !reaches(&acts, after) {
            acts.extend(read(reads, &page(last - 1), TIMELINE).await?.0);
        }
        if !reaches(&acts, after) {
            return Ok(None);
        }
    }
    Ok(Some(acts))
}

/// What was done in a thread back to `after`. `None` when that is too much.
async fn acts(
    reads: &mut Reads<'_>,
    event: &AccountNotification,
    after: DateTime<Utc>,
) -> Result<Option<Vec<Act>>, Failure> {
    let (repo, number) = (&event.repo, event.number);
    let thing = format!("repos/{repo}/issues/{number}");
    let Some(mut acts) = timeline(reads, &thing, after).await? else {
        return Ok(None);
    };
    let looks_new = !reaches(&acts, after);
    if event.subject == NotificationType::PullRequest {
        let after = stamp(after);
        let path =
            format!("repos/{repo}/pulls/{number}/comments?since={after}&per_page={PER_PAGE}");
        let (comments, _) = read(reads, &path, COMMENTS).await?;
        if comments.len() >= PER_PAGE {
            return Ok(None);
        }
        // The timeline has some of the same.
        acts.retain(|act| act.event != "line-commented");
        acts.extend(comments);
    }
    if looks_new {
        acts.extend(read(reads, &thing, OPENING).await?.0);
    }
    Ok(Some(acts))
}

/// Takes in what GitHub listed at `at`, without what only the account did, and
/// says what the others did. `low`: few of the login's hourly requests are left.
pub(super) async fn take_in(
    cfg: &Config,
    login: &str,
    place: &mut Place,
    mut events: Vec<AccountNotification>,
    at: DateTime<Utc>,
    low: bool,
) {
    // After a pause everything is told, so nothing more is asked.
    let news = if place.looked_shortly_before(at) {
        place.news(&events)
    } else {
        Vec::new()
    };
    let mut accounted = Vec::new();
    let mut reads = Reads { cfg, low };
    for event in news.into_iter().take(MOST) {
        if reads.low {
            // The others stay `changed`: the login has more to do than this.
            break;
        }
        let Some(after) = place.accounted_until(&event.thread_id) else {
            continue;
        };
        let acts = match acts(&mut reads, &event, after).await {
            Ok(Some(acts)) => acts,
            Ok(None) => continue,
            Err(failure) => {
                tracing::debug!(event = %event.event_id, code = %failure.code, "who changed it on GitHub cannot be read; it is told");
                if failure.lasts() {
                    continue;
                }
                break;
            }
        };
        // A commit can carry a time that is still to come.
        let times = acts.iter().filter_map(|act| act.at);
        let newest = times.filter(|time| *time <= at).max();
        let (own, others) = since(login, &acts, after);
        if others.is_empty() && (own || place.may_have_read(&event)) {
            // It is seen, and no news. What waits of the thread from before
            // still does.
            place.saw(&event, newest);
            continue;
        }
        let thread = &event.thread_id;
        let items: Vec<_> = others.iter().filter_map(|act| act.item(thread)).collect();
        if !items.is_empty()
            && let Some(listed) = events.iter_mut().find(|e| e.event_id == event.event_id)
        {
            listed.items.clear();
            listed.add(items);
        }
        accounted.push((event.thread_id, newest));
    }
    place.take_in(events, at);
    for (thread, newest) in accounted {
        place.account_for(&thread, newest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + second, 0).unwrap()
    }

    /// Whether an event with these acts is left out.
    fn own(acts: &[Act]) -> bool {
        let (own, others) = since("mona", acts, at(0));
        own && others.is_empty()
    }

    fn act(event: &str, second: i64, who: &str) -> Act {
        Act {
            id: String::new(),
            event: event.into(),
            at: Some(at(second)),
            who: (!who.is_empty()).then(|| who.into()),
        }
    }

    #[test]
    fn only_what_the_account_did_alone_is_its_own() {
        let comment = act("commented", 10, "Mona");
        assert!(own(std::slice::from_ref(&comment)));
        // What came before was told.
        assert!(own(&[act("commented", 0, "hubot"), comment.clone()]));
        // Whoever it mentions did nothing.
        let mentioned = act("mentioned", 10, "hubot");
        assert!(own(&[comment.clone(), mentioned.clone()]));
        assert!(own(&[act("closed", 11, "mona"), comment.clone()]));

        assert!(!own(&[comment.clone(), act("reviewed", 5, "hubot")]));
        assert!(!own(&[comment.clone(), act("commented", 12, "")]));
        // Nothing says who it was.
        assert!(!own(&[]));
        assert!(!own(&[mentioned]));
        assert!(!own(&[act("commented", 0, "mona")]));
    }

    #[test]
    fn who_names_the_account_in_an_edit_is_somebody_else() {
        let label = act("labeled", 10, "mona");
        let named = act("mentioned", 9, "Mona");
        let acts = [label.clone(), named.clone()];
        assert_eq!(since("mona", &acts, at(0)), (true, vec![&named]));
        // It was told before.
        assert!(own(&[label.clone(), act("mentioned", 0, "mona")]));
        // The account quotes a line with its own name.
        let answer = act("commented", 9, "mona");
        assert!(own(&[answer.clone(), named.clone()]));
        let later = act("mentioned", 15, "mona");
        assert!(!own(&[answer, later]));
        // In a comment of its own it is one thing, not two.
        let comment = act("commented", 9, "hubot");
        let acts = [label, named, comment.clone()];
        assert_eq!(since("mona", &acts, at(0)), (true, vec![&comment]));
    }

    /// With jq, since gh runs a filter only on what a server sent. GitHub's
    /// runners have one.
    #[test]
    fn each_comment_on_a_commit_is_an_act() {
        let timeline = serde_json::json!([
            { "event": "commit-commented", "commit_id": "abc", "comments": [
                { "id": 1, "created_at": at(5), "user": { "login": "hubot" } },
                { "id": 2, "created_at": at(6), "user": { "login": "mona" } },
            ] },
            { "id": 3, "event": "labeled", "created_at": at(7), "actor": { "login": "mona" } },
        ]);
        let run = std::process::Command::new("jq")
            .args(["-n", "--argjson", "timeline"])
            .arg(timeline.to_string())
            .arg(format!("$timeline | {TIMELINE}"))
            .output();
        let out = match run {
            Ok(out) => out,
            Err(e) => {
                let is_ci = std::env::var_os("GITHUB_ACTIONS").is_some();
                assert!(!is_ci, "no jq to test with: {e}");
                return;
            }
        };
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        let acts: Vec<Act> = serde_json::from_slice(&out.stdout).unwrap();
        let ids: Vec<&str> = acts.iter().map(|act| act.id.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3"]);
        let (_, others) = since("mona", &acts, at(0));
        assert_eq!(others, [&acts[0]]);
    }

    #[test]
    fn a_commit_is_the_accounts_own_only_with_its_force_push() {
        let commit = act("committed", 5, "");
        assert!(!own(std::slice::from_ref(&commit)));
        let comment = act("commented", 9, "mona");
        assert!(!own(&[commit.clone(), comment]));
        let forced = act("head_ref_force_pushed", 7, "mona");
        assert!(own(&[commit.clone(), forced.clone()]));
        assert!(!own(&[commit.clone(), forced, act("committed", 8, "")]));
        assert!(!own(&[commit, act("head_ref_force_pushed", 7, "hubot")]));
    }

    #[test]
    fn two_changes_of_one_second_are_two_items() {
        let id = |id: &str| {
            let act = Act {
                id: id.into(),
                ..act("commented", 5, "hubot")
            };
            act.item("7001").unwrap().event_id
        };
        assert_eq!(id("31"), "7001:commented:31");
        assert_ne!(id("31"), id("32"));
        assert_eq!(id(""), format!("7001:commented:{}", stamp(at(5))));
    }
}
