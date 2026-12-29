//! How the reads ask GitHub: one gh run, and a failure a screen can act on.
//!
//! The older wrappers hand gh's stderr on as text. These say what happened
//! with a `code` (see [`classify`]), so a screen can offer what helps.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::gh::{self, GhError, GhOutcome};
use crate::repo;

/// gh's stdout for these reads, whatever `max_output_bytes` says: a pull
/// request's files with their patches pass the 1 MiB of the default.
const READ_BYTES: usize = 24 * 1024 * 1024;

/// The parts of a repository that a read was asked about. It is only made
/// from a [`repo::Repo`] or a [`repo::Place`], which were checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Repo {
    pub host: Option<String>,
    pub owner: String,
    pub name: String,
}

impl From<&repo::Repo> for Repo {
    fn from(checked: &repo::Repo) -> Self {
        Self::of_parts(checked.parts())
    }
}

impl Repo {
    /// Its host may be gh's own, which gh is not to be told: `chosen` of the
    /// lists takes it out.
    pub fn of_place(checked: &repo::Place) -> Self {
        Self::of_parts(checked.parts())
    }

    fn of_parts((host, owner, name): (Option<&str>, &str, &str)) -> Self {
        Self {
            host: host.map(str::to_string),
            owner: owner.to_string(),
            name: name.to_string(),
        }
    }

    /// `owner/name`, as the answers write it, with the host of an Enterprise
    /// one so that the name can be sent back.
    pub fn full(&self) -> String {
        match &self.host {
            Some(host) => format!("{host}/{}/{}", self.owner, self.name),
            None => format!("{}/{}", self.owner, self.name),
        }
    }

    /// It in lower case, to compare: GitHub takes a name in any.
    pub fn lower(&self) -> Self {
        Self {
            host: self.host.as_deref().map(str::to_ascii_lowercase),
            owner: self.owner.to_ascii_lowercase(),
            name: self.name.to_ascii_lowercase(),
        }
    }

    /// The REST path of something in it.
    pub fn path(&self, rest: &str) -> String {
        format!("repos/{}/{}/{rest}", self.owner, self.name)
    }
}

pub(crate) fn failure(code: &'static str, message: impl Into<String>) -> Error {
    GhError::new(code, message).into()
}

/// The same error, with its code at the beginning of its words. The SDK that
/// pages use passes the words on and not the code. Functions that were released
/// without it keep the words they have.
pub(crate) fn coded(error: Error) -> Error {
    match error {
        Error::Remote {
            code,
            message,
            stacktrace,
        } => Error::Remote {
            message: format!("{code}: {message}"),
            code,
            stacktrace,
        },
        other => other,
    }
}

/// Something GitHub kept from an answer that still came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Problem {
    /// `missing_scope`, `saml` (the organization wants the token authorized),
    /// `forbidden`, or `not_answered` for a part GitHub failed to give this
    /// time.
    pub code: String,
    /// GitHub's own words.
    pub message: String,
}

impl Problem {
    pub fn of(error: &Error) -> Self {
        match error {
            Error::Remote { code, message, .. } => Self {
                code: code.clone(),
                message: message.clone(),
            },
            other => Self {
                code: "github_error".into(),
                message: other.to_string(),
            },
        }
    }
}

/// What a GraphQL read answered.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
    pub data: Value,
    /// What was kept from it: `data` has a null in that place.
    pub problems: Vec<Problem>,
    /// The same for one of several repositories asked for by name (the fields
    /// `r0`, `r1`…), by its place: one of them, or what was asked of it, may
    /// not be there at all.
    pub missing: Vec<(usize, Problem)>,
    /// `problems` again, each with the place of the repository it is about,
    /// where GitHub names one of several.
    pub kept_back: Vec<(Option<usize>, Problem)>,
    /// GitHub failed to say what the base branch requires, which is more than
    /// keeping it back: asked again, it may. All else is there.
    pub rules_failed: Option<Problem>,
}

/// Run `gh api graphql` with the query and its variables on stdin, so that no
/// value is read as a flag, a file or a number.
pub(crate) async fn graphql(
    cfg: &Config,
    host: Option<&str>,
    query: &str,
    variables: Value,
) -> Result<Answer, Error> {
    let mut args = args(["api", "graphql", "--input", "-"]);
    push_host(&mut args, host);
    let body = json!({ "query": query, "variables": variables }).to_string();
    // One that ran out of time went out, and may have been charged.
    let timed_out = |error: &Error| {
        if matches!(error, Error::Remote { code, .. } if code == "timeout") {
            super::budget::count(cfg, host, &Value::Null);
        }
    };
    let out = run(cfg, &args, Some(body.clone())).await;
    let mut out = out.inspect_err(timed_out)?;
    // What only reads can be asked twice; what writes may have written.
    if gave_up(&out) && !query.trim_start().starts_with("mutation") {
        super::budget::count(cfg, host, &Value::Null);
        tokio::time::sleep(AGAIN_AFTER).await;
        let again = run(cfg, &args, Some(body)).await;
        out = again.inspect_err(timed_out)?;
    }
    // gh exits 1 when the answer carries `errors`; the body is on stdout.
    let body: Option<Value> = serde_json::from_str(out.stdout.trim()).ok();
    // Not without a connection: that would use up points nobody was charged.
    if let Some(body) = &body {
        super::budget::count(cfg, host, &body["data"]);
    }
    let answer = match body {
        // Its body has the words and not the status, and that says whether a
        // write may have happened.
        Some(body) if body["data"].is_null() && out.stderr.contains("HTTP 50") => {
            return Err(classify(&out));
        }
        Some(body) => read_answer(body)?,
        None => return Err(classify(&out)),
    };
    // Whoever asked, a screen, a page or a watch: all of them share the hour.
    super::limit::saw(cfg, host, &answer.data);
    Ok(answer)
}

/// Before a read that GitHub gave up on is asked again.
const AGAIN_AFTER: Duration = Duration::from_millis(500);

/// GitHub's own side failed, or took more than the ten seconds it gives a
/// query: it goes through as often as not when asked again.
fn gave_up(out: &GhOutcome) -> bool {
    out.exit_code != Some(0)
        && ["HTTP 502", "HTTP 503", "HTTP 504"]
            .iter()
            .any(|code| out.stderr.contains(code))
}

/// A GraphQL answer with `errors` is still one when every error only keeps a
/// part of it back.
pub(crate) fn read_answer(mut body: Value) -> Result<Answer, Error> {
    let mut problems: Vec<Problem> = Vec::new();
    let mut missing: Vec<(usize, Problem)> = Vec::new();
    let mut kept_back: Vec<(Option<usize>, Problem)> = Vec::new();
    let mut rules_failed = None;
    for error in body["errors"].as_array().into_iter().flatten() {
        let message = error["message"]
            .as_str()
            .unwrap_or("GitHub refused the query");
        let kind = error["type"].as_str().unwrap_or("");
        let code = graphql_code(kind, message);
        let problem = || Problem {
            code: code.to_string(),
            message: message.to_string(),
        };
        let one_of = error["path"][0]
            .as_str()
            .and_then(|field| field.strip_prefix('r')?.parse::<usize>().ok());
        if let Some(n) = one_of.filter(|n| {
            matches!(code, "not_found" | "missing_scope" | "saml" | "forbidden")
                && body["data"]
                    .get(format!("r{n}"))
                    .is_some_and(|field| field.is_null() || code == "not_found")
        }) {
            missing.push((n, problem()));
            continue;
        }
        // One of several by their ids that is deleted: it is null there, and the
        // others are as good as ever.
        if code == "not_found" && error["path"][0] == "nodes" && body["data"]["nodes"].is_array() {
            continue;
        }
        let partial = matches!(code, "missing_scope" | "saml" | "forbidden");
        // Which checks its branch requires is a word beside them. Without it, it is
        // not said, and nothing else of the answer is missing.
        let mut path = error["path"].as_array().into_iter().flatten();
        if !body["data"].is_null() && path.any(|part| part == "baseRef") {
            if !partial {
                rules_failed = Some(problem());
            }
            continue;
        }
        if !partial || body["data"].is_null() {
            return Err(failure(code, message));
        }
        if !problems.iter().any(|p| p.message == message) {
            problems.push(problem());
        }
        // One message for each of a hundred checks is said once.
        let kept = (one_of, problem());
        if !kept_back.contains(&kept) {
            kept_back.push(kept);
        }
    }
    let data = body["data"].take();
    if data.is_null() {
        let message = body["message"].as_str().unwrap_or("GitHub sent no data");
        return Err(failure(text_code(message), message));
    }
    Ok(Answer {
        data,
        problems,
        missing,
        kept_back,
        rules_failed,
    })
}

fn graphql_code(kind: &str, message: &str) -> &'static str {
    match kind {
        "INSUFFICIENT_SCOPES" => "missing_scope",
        "NOT_FOUND" => "not_found",
        "RATE_LIMITED" => "rate_limited",
        "FORBIDDEN" if message.contains("SAML") => "saml",
        "FORBIDDEN" => "forbidden",
        _ => text_code(message),
    }
}

/// `gh api <path>`, parsed.
pub(crate) async fn rest(cfg: &Config, host: Option<&str>, path: &str) -> Result<Value, Error> {
    let mut args = args(["api", path]);
    push_host(&mut args, host);
    let out = run(cfg, &args, None).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    serde_json::from_str(out.stdout.trim())
        .map_err(|e| failure("github_error", format!("GitHub sent no JSON: {e}")))
}

/// The error of an answer that is over `READ_BYTES`.
pub(crate) const TOO_BIG: &str = "too_big";

/// A gh run for a read: a wider capture, and a timeout that is an error.
pub(crate) async fn run(
    cfg: &Config,
    args: &[String],
    stdin: Option<String>,
) -> Result<GhOutcome, Error> {
    let mut cfg = cfg.clone();
    cfg.max_output_bytes = cfg.max_output_bytes.max(READ_BYTES);
    let out = gh::run(&cfg, args, stdin, None)
        .await
        .map_err(Error::from)?;
    if out.timed_out {
        return Err(GhError::timeout(out.duration_ms).into());
    }
    if out.stdout_truncated {
        return Err(failure(TOO_BIG, "GitHub's answer is over 24 MB"));
    }
    Ok(out)
}

/// The same for a log, whose end counts: over the limit its start is missing, and
/// `stdout_truncated` says so.
pub(crate) async fn run_for_end(cfg: &Config, args: &[String]) -> Result<GhOutcome, Error> {
    let mut cfg = cfg.clone();
    cfg.max_output_bytes = cfg.max_output_bytes.max(READ_BYTES);
    let out = gh::run_for_end(&cfg, args).await.map_err(Error::from)?;
    if out.timed_out {
        return Err(GhError::timeout(out.duration_ms).into());
    }
    Ok(out)
}

pub(crate) fn args<const N: usize>(parts: [&str; N]) -> Vec<String> {
    crate::functions::argv(parts)
}

pub(crate) fn push_host(args: &mut Vec<String>, host: Option<&str>) {
    crate::functions::push_opt(args, "--hostname", host);
}

/// Why GitHub refused a `gh api` call. gh prints GitHub's body on stdout, and
/// on stderr only its `message`: "Unprocessable Entity" for an approval of
/// one's own pull request. The reason is in `errors`: texts, or objects.
pub(crate) fn reason(out: &GhOutcome) -> Option<String> {
    let body: Value = serde_json::from_str(out.stdout.trim()).ok()?;
    let one = |e: &Value| -> Option<String> {
        if let Some(said) = e.as_str().or_else(|| e["message"].as_str()) {
            return Some(said.trim().to_string()).filter(|s| !s.is_empty());
        }
        let about = [&e["resource"], &e["field"]];
        let about: Vec<&str> = about.iter().filter_map(|v| v.as_str()).collect();
        let what = e["code"].as_str()?.replace('_', " ");
        Some(format!("{}: {what}", about.join(" ")))
    };
    let said: Vec<String> = match &body["errors"] {
        Value::Array(all) => all.iter().filter_map(one).collect(),
        other => one(other).into_iter().collect(),
    };
    (!said.is_empty()).then(|| said.join(". ").chars().take(600).collect())
}

/// What a failed gh run was: `not_signed_in`, `bad_token`, `missing_scope`
/// (the message names it), `saml`, `rate_limited`, `forbidden`, `not_found`,
/// `offline` or `github_error`, with GitHub's reason, or gh's words.
pub(crate) fn classify(out: &GhOutcome) -> Error {
    let said = [out.stderr.trim(), out.stdout.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("gh failed without saying why");
    let words: String = said.chars().take(600).collect();
    let reason = reason(out);
    // gh keeps exit code 4 for "sign in first".
    let code = if out.exit_code == Some(4) {
        "not_signed_in"
    } else {
        match (text_code(&words), &reason) {
            ("github_error", Some(reason)) => text_code(reason),
            (code, _) => code,
        }
    };
    failure(code, reason.unwrap_or(words))
}

fn text_code(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if has(&["gh auth login", "not logged in"]) {
        "not_signed_in"
    } else if has(&["bad credentials", "http 401"]) {
        "bad_token"
    } else if has(&["rate limit", "http 429"]) {
        "rate_limited"
    } else if has(&["required scopes", "this api operation needs the"]) {
        "missing_scope"
    } else if has(&["saml"]) {
        "saml"
    } else if has(&["could not resolve to", "http 404", "not found"]) {
        "not_found"
    } else if has(&[
        "not accessible by",
        "http 403",
        "must have admin",
        "write access",
    ]) {
        "forbidden"
    } else if has(&[
        "error connecting to",
        "could not resolve host",
        "no such host",
        "dial tcp",
    ]) {
        "offline"
    } else {
        "github_error"
    }
}

/// What is left of the hour's GraphQL points, from `rateLimit`.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Rate {
    /// Points an hour.
    pub limit: u64,
    /// Points left until `reset_at`.
    pub remaining: u64,
    /// When the hour starts over (RFC 3339).
    pub reset_at: String,
}

impl Rate {
    pub fn read(data: &Value) -> Option<Self> {
        let rate = &data["rateLimit"];
        Some(Self {
            limit: rate["limit"].as_u64()?,
            remaining: rate["remaining"].as_u64()?,
            reset_at: rate["resetAt"].as_str()?.to_string(),
        })
    }

    /// How long a list may stand before it is read again. A page of
    /// `github::pending` takes 15 of the hour's 5,000 points, and so does one
    /// of `github::repo::overview`: two minutes while most of them are
    /// there, and longer as they go. A screen reads at most twice as often
    /// after a write, and no more often than this once it is over two minutes.
    pub fn list_refresh_ms(rate: Option<&Self>, now: chrono::DateTime<chrono::Utc>) -> u64 {
        (2 * Self::refresh_ms(rate, now)).min(15 * 60_000)
    }

    /// The same for one pull request or issue: a minute, longer as the hour's
    /// points go, and past a twentieth of them until they are back (15 minutes
    /// at most).
    pub fn refresh_ms(rate: Option<&Self>, now: chrono::DateTime<chrono::Utc>) -> u64 {
        const MINUTE: u64 = 60_000;
        let Some(rate) = rate.filter(|r| r.limit > 0) else {
            return MINUTE;
        };
        match rate.remaining * 100 / rate.limit {
            0..=4 => chrono::DateTime::parse_from_rfc3339(&rate.reset_at)
                .map(|at| (at.with_timezone(&chrono::Utc) - now).num_milliseconds())
                .unwrap_or(0)
                .clamp(5 * MINUTE as i64, 15 * MINUTE as i64) as u64,
            5..=19 => 5 * MINUTE,
            20..=39 => 2 * MINUTE,
            _ => MINUTE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(error: Error) -> String {
        match error {
            Error::Remote { code, .. } => code,
            other => panic!("{other}"),
        }
    }

    fn failed(exit: i32, stderr: &str) -> GhOutcome {
        GhOutcome {
            stdout: String::new(),
            stderr: stderr.into(),
            exit_code: Some(exit),
            duration_ms: 1,
            timed_out: false,
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    #[test]
    fn a_failure_says_what_would_help() {
        for (exit, stderr, wants) in [
            (
                4,
                "To get started with GitHub CLI, please run:  gh auth login",
                "not_signed_in",
            ),
            (1, "gh: Bad credentials (HTTP 401)", "bad_token"),
            (
                1,
                "gh: API rate limit exceeded for user ID 1. (HTTP 403)",
                "rate_limited",
            ),
            (
                1,
                "gh: Not Found (HTTP 404)\ngh: This API operation needs the \"repo\" scope.",
                "missing_scope",
            ),
            (
                1,
                "gh: Resource not accessible by personal access token (HTTP 403)",
                "forbidden",
            ),
            (
                1,
                "gh: Resource protected by organization SAML enforcement. (HTTP 403)",
                "saml",
            ),
            (1, "gh: Not Found (HTTP 404)", "not_found"),
            (
                1,
                "error connecting to api.github.com\ncheck your internet connection",
                "offline",
            ),
            (1, "something else", "github_error"),
        ] {
            assert_eq!(code(classify(&failed(exit, stderr))), wants, "{stderr}");
        }
    }

    /// What gh 2.107 prints for a refused `gh api`: GitHub's body on stdout,
    /// and one line on stderr, which has no reason in it.
    #[test]
    fn a_refusal_says_githubs_reason() {
        for (stderr, stdout, wants, words) in [
            (
                "gh: Unprocessable Entity (HTTP 422)",
                r#"{"message":"Unprocessable Entity","errors":["Review Can not approve your own pull request"],"documentation_url":"https://docs.github.com/rest","status":"422"}"#,
                "github_error",
                "Review Can not approve your own pull request",
            ),
            (
                "gh: Validation Failed (HTTP 422)",
                r#"{"message":"Validation Failed","errors":[{"resource":"PullRequestReviewComment","code":"custom","field":"line","message":"line must be part of the diff"},{"resource":"Label","field":"name","code":"already_exists"}]}"#,
                "github_error",
                "line must be part of the diff. Label name: already exists",
            ),
            (
                "gh: Something is off (Unprocessable Entity)",
                r#"{"message":"Unprocessable Entity","errors":"Something is off"}"#,
                "github_error",
                "Something is off",
            ),
            (
                "gh: Not Found (HTTP 404)\ngh: This API operation needs the \"repo\" scope.",
                r#"{"message":"Not Found","status":"404"}"#,
                "missing_scope",
                "gh: Not Found (HTTP 404)\ngh: This API operation needs the \"repo\" scope.",
            ),
            (
                "gh: broken pipe",
                "half an answ",
                "github_error",
                "gh: broken pipe",
            ),
        ] {
            let mut out = failed(1, stderr);
            out.stdout = stdout.into();
            let Error::Remote { code, message, .. } = classify(&out) else {
                panic!("{stderr}");
            };
            assert_eq!((code.as_str(), message.as_str()), (wants, words));
        }
    }

    #[test]
    fn an_answer_with_a_part_kept_back_is_still_an_answer() {
        let answer = read_answer(json!({
            "data": { "viewer": { "login": "ana" } },
            "errors": [
                { "type": "INSUFFICIENT_SCOPES", "message": "needs ['read:org']" },
                { "type": "INSUFFICIENT_SCOPES", "message": "needs ['read:org']" },
                { "type": "FORBIDDEN", "message": "Resource protected by organization SAML enforcement." }
            ]
        }))
        .unwrap();
        assert_eq!(answer.data["viewer"]["login"], "ana");
        let codes: Vec<_> = answer.problems.iter().map(|p| p.code.as_str()).collect();
        assert_eq!(codes, ["missing_scope", "saml"]);
    }

    // Prevents: an item that is not shown, or whose checks seem kept back, because
    // GitHub did not say the rules of its branch.
    #[test]
    fn rules_that_cannot_be_read_are_no_problem() {
        let path = ["repository", "issueOrPullRequest", "baseRef", "rules"];
        for (error, failed) in [
            (
                json!({ "type": "FORBIDDEN", "message": "Resource not accessible by personal access token", "path": path }),
                false,
            ),
            // Without a type: it went wrong on GitHub's side.
            (
                json!({ "message": "Something went wrong while executing your query.", "path": path }),
                true,
            ),
        ] {
            let data = json!({ "repository": { "issueOrPullRequest": { "number": 482, "baseRef": null } } });
            let answer = read_answer(json!({ "data": data, "errors": [error] })).unwrap();
            assert_eq!(answer.data, data);
            assert!(answer.problems.is_empty() && answer.kept_back.is_empty());
            assert_eq!(answer.rules_failed.is_some(), failed);
            // With nothing else there it is a failure as any other.
            assert!(read_answer(json!({ "data": null, "errors": [error] })).is_err());
        }
    }

    #[test]
    fn what_was_kept_back_says_of_which_repository() {
        let refused =
            |path: Value| json!({ "type": "FORBIDDEN", "path": path, "message": "not accessible" });
        let answer = read_answer(json!({
            "data": { "r0": { "pullRequest": {} }, "r1": { "pullRequest": {} }, "viewer": null },
            "errors": [
                refused(json!(["r1", "pullRequest", "checks", 0])),
                refused(json!(["r1", "pullRequest", "checks", 1])),
                refused(json!(["viewer"])),
            ]
        }))
        .unwrap();
        let places: Vec<_> = answer.kept_back.iter().map(|(at, _)| *at).collect();
        assert_eq!(places, [Some(1), None]);
        assert_eq!(answer.problems.len(), 1);
    }

    /// Asked for several by their ids, and one is deleted.
    #[test]
    fn one_that_is_gone_keeps_back_none_of_the_others() {
        let gone = json!({ "type": "NOT_FOUND", "path": ["nodes", 1], "message": "Could not resolve to a node" });
        let answer = read_answer(
            json!({ "data": { "nodes": [{ "id": "a" }, null] }, "errors": [gone.clone()] }),
        );
        let answer = answer.unwrap();
        assert_eq!(answer.data["nodes"][0]["id"], "a");
        assert!(answer.problems.is_empty());
        let nothing = read_answer(json!({ "data": { "nodes": null }, "errors": [gone] }));
        assert_eq!(code(nothing.unwrap_err()), "not_found");
    }

    #[test]
    fn one_thing_that_is_gone_does_not_take_the_others_along() {
        let answer = read_answer(json!({
            "data": { "r0": { "pullRequest": null }, "r1": { "pullRequest": { "number": 2 } } },
            "errors": [{ "type": "NOT_FOUND", "path": ["r0", "pullRequest"], "message": "Could not resolve to a PullRequest" }]
        }))
        .unwrap();
        assert_eq!(answer.missing.len(), 1);
        assert_eq!(
            (answer.missing[0].0, answer.missing[0].1.code.as_str()),
            (0, "not_found")
        );
        assert_eq!(answer.data["r1"]["pullRequest"]["number"], 2);
    }

    #[test]
    fn an_answer_without_data_or_with_another_error_fails() {
        let none =
            json!({ "data": null, "errors": [{ "type": "INSUFFICIENT_SCOPES", "message": "x" }] });
        assert_eq!(code(read_answer(none).unwrap_err()), "missing_scope");
        let gone = json!({ "data": { "repository": null }, "errors": [{ "type": "NOT_FOUND", "message": "Could not resolve to a Repository" }] });
        assert_eq!(code(read_answer(gone).unwrap_err()), "not_found");
        let limited = json!({ "message": "API rate limit exceeded for user ID 1." });
        assert_eq!(code(read_answer(limited).unwrap_err()), "rate_limited");
    }

    #[test]
    fn a_repo_goes_back_as_it_came() {
        let of = |text: &str| Repo::from(&text.parse().unwrap());
        assert_eq!(of("acme/shop").full(), "acme/shop");
        crate::repo::allow_hosts(&["ghe.example.com".into()]);
        let own = of("ghe.example.com/acme/shop");
        assert_eq!(own.host.as_deref(), Some("ghe.example.com"));
        assert_eq!(own.full(), "ghe.example.com/acme/shop");
        assert_eq!(own.path("pulls/7"), "repos/acme/shop/pulls/7");
    }

    #[test]
    fn a_list_is_read_less_often_as_the_points_go() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-18T14:26:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let rate = |remaining, reset: &str| Rate {
            limit: 5000,
            remaining,
            reset_at: reset.into(),
        };
        let at = |r: Rate| Rate::refresh_ms(Some(&r), now) / 60_000;
        assert_eq!(Rate::refresh_ms(None, now), 60_000);
        assert_eq!(at(rate(4000, "2026-12-18T15:00:00Z")), 1);
        assert_eq!(at(rate(1500, "2026-12-18T15:00:00Z")), 2);
        assert_eq!(at(rate(400, "2026-12-18T15:00:00Z")), 5);
        assert_eq!(at(rate(10, "2026-12-18T14:36:00Z")), 10);
        assert_eq!(at(rate(10, "2026-12-18T15:20:00Z")), 15);
        assert_eq!(at(rate(10, "nonsense")), 5);
        let list = |r: Rate| Rate::list_refresh_ms(Some(&r), now) / 60_000;
        assert_eq!(Rate::list_refresh_ms(None, now), 120_000);
        assert_eq!(list(rate(4000, "2026-12-18T15:00:00Z")), 2);
        assert_eq!(list(rate(1500, "2026-12-18T15:00:00Z")), 4);
        assert_eq!(list(rate(400, "2026-12-18T15:00:00Z")), 10);
        assert_eq!(list(rate(10, "2026-12-18T14:36:00Z")), 15);
    }

    /// Everything open on a computer (what waits, and four repositories) with
    /// an agent that writes all the time: an hour's points last the hour.
    #[test]
    fn an_hour_of_screens_fits_in_an_hour_of_points() {
        let start = chrono::DateTime::parse_from_rfc3339("2026-12-18T14:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let mut rate = Rate {
            limit: 5000,
            remaining: 5000,
            reset_at: "2026-12-18T15:00:00Z".into(),
        };
        let mut second = 0;
        while second < 3600 {
            let took = 25 + 4 * 15;
            assert!(rate.remaining > took, "nothing is left after {second} s");
            rate.remaining -= took;
            let now = start + chrono::Duration::seconds(second);
            second += match Rate::list_refresh_ms(Some(&rate), now) {
                120_000 => 60,
                ms => ms as i64 / 1000,
            };
        }
    }
}
