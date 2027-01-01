//! One look at the account's notifications.
//!
//! `GET /notifications` is asked for what changed since the last look, with
//! the `ETag` of the last answer. GitHub documents `If-Modified-Since` for
//! this, but answers it with the whole list again and counts the request; with
//! `If-None-Match` an unchanged list is a 304 that costs none of the hour's
//! requests. The `ETag` is that of the list, not of the address: it still holds
//! when `since` moves on and leaves out nothing that was listed (all tried with
//! gh 2.108 in December 2026).

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use serde_json::Value;

use super::{AccountNotification, NotificationItem, NotificationType};
use crate::config::Config;
use crate::gh::GhOutcome;
use crate::reads::gh;

/// `participating`: what the account wrote, takes part in or was named in, not
/// everything in a repository it watches. `all`: also what a person has read
/// by now, since reading it on a phone doesn't mean that an automation saw it.
const LIST: &str = "notifications?all=true&participating=true&per_page=50";
const PER_PAGE: usize = 50;
/// One request while somebody observes. More only after a pause in which more
/// than a page changed.
const PAGES: usize = 4;
/// GitHub's own default of `X-Poll-Interval`, in seconds.
const POLL_INTERVAL: u64 = 60;

pub(super) enum Answer {
    /// Nothing changed.
    Same {
        /// GitHub's clock when it answered.
        at: DateTime<Utc>,
        wait: Duration,
    },
    Changed {
        events: Vec<AccountNotification>,
        at: DateTime<Utc>,
        etag: Option<String>,
        /// As [`Page::runs_low`].
        low: bool,
        wait: Duration,
    },
}

/// Why there is no answer.
#[derive(Debug)]
pub(super) struct Failure {
    /// As [`gh::classify`] names it.
    pub code: String,
    said: String,
    /// How long GitHub asked to be left alone, when it did.
    pub wait: Option<Duration>,
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        let (code, said) = match e {
            Error::Remote { code, message, .. } => (code, message),
            other => ("github_error".to_string(), other.to_string()),
        };
        Self {
            code,
            said,
            wait: None,
        }
    }
}

impl Failure {
    pub fn account_changed() -> Self {
        Self {
            code: "account_changed".into(),
            said: "gh signed in as somebody else meanwhile".into(),
            wait: None,
        }
    }

    /// Asking again with the same token brings the same answer.
    pub fn lasts(&self) -> bool {
        self.wait.is_none()
            && matches!(
                self.code.as_str(),
                "forbidden"
                    | "missing_scope"
                    | "not_found"
                    | "saml"
                    | "bad_token"
                    | "not_signed_in"
            )
    }

    /// What a person reads in `github::info`.
    pub fn in_words(&self) -> String {
        // Only the first line: a second one can carry a sign-in address.
        let said = self.said.lines().next().unwrap_or_default().trim();
        if !self.lasts() {
            return format!(
                "GitHub's notifications could not be read ({}): {said}",
                self.code
            );
        }
        let what = match self.code.as_str() {
            "bad_token" | "not_signed_in" => {
                "gh is not signed in to GitHub, or its token is no longer valid. Sign in with `gh auth login`, or set `token` in the github configuration."
            }
            _ => {
                "GitHub does not let this token read notifications. It takes the sign-in of `gh auth login` or a classic personal access token, with the scope `notifications` or `repo`. It refuses fine-grained tokens and the tokens of a GitHub App."
            }
        };
        format!(
            "{what} The worker tries again when the token changes, and once an hour. GitHub said: {said}"
        )
    }
}

/// GitHub's answer to one request, as `gh api --include` prints it.
pub(super) struct Page {
    status: u16,
    /// The names in lower case.
    headers: Vec<(String, String)>,
    pub body: String,
}

impl Page {
    fn of(stdout: &str) -> Option<Self> {
        let raw = stdout.strip_prefix("HTTP/")?;
        let (head, body) = raw
            .split_once("\r\n\r\n")
            .or_else(|| raw.split_once("\n\n"))?;
        let mut lines = head.lines();
        let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
            .collect();
        Some(Self {
            status,
            headers,
            body: body.to_string(),
        })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.header(name)?.parse().ok()
    }

    /// The last page of a list that is longer than one.
    pub fn last_page(&self) -> u64 {
        let links = self.header("link").unwrap_or_default().split(',');
        links
            .filter(|link| link.contains("rel=\"last\""))
            .filter_map(|link| link.split_once('<')?.1.split_once('>'))
            .flat_map(|(address, _)| address.split(['?', '&']))
            .find_map(|part| part.strip_prefix("page=")?.parse().ok())
            .unwrap_or(1)
    }

    /// Whether less than a fifth of the login's hourly requests is left: where
    /// the watches look only every ten minutes (`Rate` in `reads/gh.rs`).
    pub fn runs_low(&self) -> bool {
        let left = self.number("x-ratelimit-remaining");
        let of = self.number("x-ratelimit-limit");
        left.zip(of).is_some_and(|(left, of)| left * 5 < of)
    }

    fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.number("x-poll-interval").unwrap_or(POLL_INTERVAL))
    }

    /// GitHub's clock, or this computer's.
    fn at(&self) -> DateTime<Utc> {
        self.header("date")
            .and_then(|date| DateTime::parse_from_rfc2822(date).ok())
            .map_or_else(Utc::now, |date| date.with_timezone(&Utc))
    }

    /// How long GitHub asks to be left alone when it refuses.
    fn asks_for(&self) -> Option<Duration> {
        if let Some(seconds) = self.number("retry-after") {
            return Some(Duration::from_secs(seconds));
        }
        if self.number("x-ratelimit-remaining") != Some(0) {
            return None;
        }
        let now = u64::try_from(Utc::now().timestamp()).unwrap_or_default();
        let reset = self.number("x-ratelimit-reset").unwrap_or_default();
        Some(Duration::from_secs(reset.saturating_sub(now)))
    }

    /// What it lists that this event is about, and whether a further page may
    /// follow.
    fn events(&self) -> Result<(Vec<AccountNotification>, bool), Failure> {
        let rows: Vec<Value> = serde_json::from_str(self.body.trim()).map_err(|e| no_list(&e))?;
        Ok((
            rows.iter().filter_map(event).collect(),
            rows.len() >= PER_PAGE,
        ))
    }
}

/// What a row says, when it is about a pull request or an issue. A discussion,
/// a commit or a release has no number that a function here reads.
fn event(row: &Value) -> Option<AccountNotification> {
    let subject = &row["subject"];
    let about = match subject["type"].as_str()? {
        "PullRequest" => NotificationType::PullRequest,
        "Issue" => NotificationType::Issue,
        _ => return None,
    };
    let updated_at = DateTime::parse_from_rfc3339(row["updated_at"].as_str()?)
        .ok()?
        .with_timezone(&Utc);
    let thread_id = row["id"].as_str()?.to_owned();
    Some(AccountNotification {
        event_id: format!("{thread_id}:{}", stamp(updated_at)),
        // Until it is read what that was.
        items: vec![NotificationItem {
            event_id: format!("{thread_id}:changed:{}", stamp(updated_at)),
            kind: "changed".into(),
            at: updated_at,
        }],
        omitted_items: 0,
        thread_id,
        repo: row["repository"]["full_name"].as_str()?.to_owned(),
        subject: about,
        number: subject["url"].as_str()?.rsplit('/').next()?.parse().ok()?,
        reason: row["reason"].as_str()?.to_owned(),
        updated_at,
    })
}

pub(super) fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(super) fn no_list(e: &serde_json::Error) -> Failure {
    gh::failure("github_error", format!("GitHub sent no list: {e}")).into()
}

/// One read, with what else `gh api` is told.
pub(super) async fn get(cfg: &Config, path: &str, more: &[&str]) -> Result<Page, Failure> {
    let mut args = gh::args(["api", "--method", "GET", "--include", path]);
    args.extend(more.iter().map(ToString::to_string));
    let out = gh::run(cfg, &args, None).await?;
    match Page::of(&out.stdout) {
        // gh ends with 1 on a 304, which is an answer here.
        Some(page) if page.status == 304 => Ok(page),
        Some(page) if page.status == 200 && out.exit_code == Some(0) => Ok(page),
        page => Err(refused(&out, page.as_ref())),
    }
}

fn refused(out: &GhOutcome, page: Option<&Page>) -> Failure {
    Failure {
        wait: page.and_then(Page::asks_for),
        ..gh::classify(out).into()
    }
}

/// What changed after `since`, or without it where the list stands now.
pub(super) async fn ask(
    cfg: &Config,
    since: Option<DateTime<Utc>>,
    etag: Option<&str>,
) -> Result<Answer, Failure> {
    let path = match since {
        Some(at) => format!("{LIST}&since={}", stamp(at)),
        None => LIST.to_string(),
    };
    let known = etag.map(|etag| format!("If-None-Match: {etag}"));
    let first = match &known {
        Some(known) => get(cfg, &path, &["-H", known]).await?,
        None => get(cfg, &path, &[]).await?,
    };
    let wait = first.poll_interval();
    if first.status == 304 {
        return Ok(Answer::Same {
            at: first.at(),
            wait,
        });
    }
    let (mut events, mut more) = first.events()?;
    let mut low = first.runs_low();
    // Where it starts needs no more than what changed in the last minutes.
    let pages = if since.is_some() { PAGES } else { 1 };
    for page in 2..=pages {
        if !more {
            break;
        }
        let next = get(cfg, &format!("{path}&page={page}"), &[]).await?;
        let (found, further) = next.events()?;
        events.extend(found);
        more = further;
        low = next.runs_low();
    }
    if more && since.is_some() {
        tracing::warn!("more changed on GitHub than is told at once; the oldest is left out");
    }
    Ok(Answer::Changed {
        events,
        // Of the first page: what changes while the others are read is not in it.
        at: first.at(),
        etag: first.header("etag").map(str::to_owned),
        low,
        wait,
    })
}

/// Whose notifications these are.
pub(super) async fn login(cfg: &Config) -> Result<String, Failure> {
    let out = gh::run(cfg, &gh::args(["api", "user", "--jq", ".login"]), None).await?;
    if out.exit_code != Some(0) {
        return Err(refused(&out, None));
    }
    Ok(out.stdout.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn failed(status: &str, headers: &str, message: &str) -> Failure {
        let out = GhOutcome {
            stdout: format!(
                "HTTP/2.0 {status}\nContent-Type: application/json\r\n{headers}\r\n{}",
                json!({ "message": message })
            ),
            stderr: format!("gh: {message} (HTTP {})", &status[..3]),
            exit_code: Some(1),
            duration_ms: 1,
            timed_out: false,
            stdout_truncated: false,
            stderr_truncated: false,
        };
        refused(&out, Page::of(&out.stdout).as_ref())
    }

    /// The first line ends as gh ends it, the others as HTTP does.
    #[test]
    fn an_answer_is_read_as_gh_prints_it() {
        let page = Page::of("HTTP/2.0 304 Not Modified\nEtag: W/\"a\"\r\nX-Poll-Interval: 90\r\nDate: Thu, 24 Dec 2026 15:36:34 GMT\r\n\r\n").unwrap();
        assert_eq!((page.status, page.body.as_str()), (304, ""));
        assert_eq!(page.header("etag"), Some("W/\"a\""));
        assert_eq!(page.poll_interval(), Duration::from_secs(90));
        assert_eq!(stamp(page.at()), "2026-12-24T15:36:34Z");
        assert_eq!(page.last_page(), 1);
        assert!(Page::of("error connecting to api.github.com").is_none());
        let link = "<https://x/timeline?per_page=100&page=2>; rel=\"next\", <https://x/timeline?per_page=100&page=7>; rel=\"last\"";
        let page = Page::of(&format!("HTTP/2.0 200 OK\nLink: {link}\r\n\r\n[]")).unwrap();
        assert_eq!(page.last_page(), 7);
    }

    #[test]
    fn a_fifth_of_the_hourly_requests_is_left_to_others() {
        let low = |headers: &str| {
            let page = Page::of(&format!("HTTP/2.0 200 OK\n{headers}\r\n[]")).unwrap();
            page.runs_low()
        };
        let left = |left: u64, of: u64| {
            low(&format!(
                "X-Ratelimit-Limit: {of}\r\nX-Ratelimit-Remaining: {left}\r\n"
            ))
        };
        assert!(!left(1000, 5000) && left(999, 5000) && left(0, 5000));
        assert!(!left(3000, 15000) && left(2999, 15000));
        assert!(!low("Etag: a\r\n"), "a server without a limit");
    }

    #[test]
    fn a_token_of_the_wrong_kind_is_not_asked_with_again() {
        for said in [
            "Resource not accessible by personal access token",
            "Resource not accessible by integration",
            "Missing the 'notifications' scope.",
        ] {
            let failure = failed("403 Forbidden", "X-Ratelimit-Remaining: 4999\r\n", said);
            assert!(failure.lasts(), "{said}: {failure:?}");
            let words = failure.in_words();
            assert!(words.contains("classic personal access token"), "{words}");
            assert!(words.contains(said), "{words}");
            assert!(words.contains("once an hour"), "{words}");
        }
        let signed_out = failed("401 Unauthorized", "", "Bad credentials");
        assert!(signed_out.lasts());
        assert!(signed_out.in_words().contains("gh auth login"));
    }

    #[test]
    fn a_limit_or_trouble_at_github_passes() {
        let limited = failed(
            "403 Forbidden",
            "Retry-After: 300\r\n",
            "You have exceeded a secondary rate limit",
        );
        assert!(!limited.lasts());
        assert_eq!(limited.wait, Some(Duration::from_secs(300)));
        let reset = Utc::now().timestamp() + 1000;
        let spent = failed(
            "403 Forbidden",
            &format!("X-Ratelimit-Remaining: 0\r\nX-Ratelimit-Reset: {reset}\r\n"),
            "API rate limit exceeded for user ID 1.",
        );
        assert!(!spent.lasts());
        assert!(spent.wait.is_some_and(|wait| wait.as_secs() > 900));
        assert!(!failed("502 Bad Gateway", "", "Server Error").lasts());
    }

    #[test]
    fn an_event_says_where_to_read_and_no_title() {
        let row = json!({
            "id": "7001", "reason": "review_requested", "unread": true,
            "updated_at": "2026-12-24T10:00:00Z",
            "subject": { "title": "Secret plans", "type": "PullRequest",
                "url": "https://api.github.com/repos/acme/shop/pulls/482" },
            "repository": { "full_name": "acme/shop", "private": true },
        });
        let said = serde_json::to_value(event(&row).unwrap()).unwrap();
        assert_eq!(
            said,
            json!({
                "event_id": "7001:2026-12-24T10:00:00Z", "thread_id": "7001",
                "repo": "acme/shop", "type": "pull_request", "number": 482,
                "reason": "review_requested", "updated_at": "2026-12-24T10:00:00Z",
                "items": [{ "event_id": "7001:changed:2026-12-24T10:00:00Z",
                    "kind": "changed", "at": "2026-12-24T10:00:00Z" }],
                "omitted_items": 0,
            })
        );
        let mut other = row.clone();
        other["subject"] = json!({ "title": "v2", "type": "Release", "url": null });
        assert_eq!(event(&other), None);
    }
}
