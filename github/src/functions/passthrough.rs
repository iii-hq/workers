//! The escape hatches: `github::exec` (any gh command, outcome as data) and
//! `github::api` (any GitHub REST endpoint via `gh api`).

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{OK, ValueResponse, argv, expect_ok, push_opt};
use crate::argv::{Part, Takes, of_api, parts};
use crate::configuration::ConfigCell;
use crate::events::{self, CalledEmitter};
use crate::gh;
use crate::repo::Program;
use crate::titles;

pub const EXEC_ID: &str = "github::exec";
pub const EXEC_DESC: &str = "Run any gh command; `args` is the argv without the leading `gh`. A non-zero exit or a timeout is returned as data, not an error. The escape hatch for everything without a typed github::* function.";

pub const API_ID: &str = "github::api";
pub const API_DESC: &str = "Call any GitHub REST endpoint via gh api and return the parsed JSON. `fields` become `-f key=value` form fields and flip the default method to POST; `body` is sent verbatim as JSON. Non-2xx responses are errors carrying gh's stderr.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecRequest {
    /// gh argv, without the leading `gh` (e.g. ["pr", "status", "-R", "o/r"]).
    pub args: Vec<String>,
    /// Bytes piped to gh's stdin (for flags like `--body-file -`).
    pub stdin: Option<String>,
    /// Per-call timeout in ms, clamped to the configured max_timeout_ms.
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApiRequest {
    /// Endpoint path with concrete owner/repo values, e.g. "rate_limit" or
    /// "repos/cli/cli/issues"; `{owner}` placeholders are not expanded.
    pub path: String,
    /// HTTP method. gh defaults to GET, or POST when fields/body are present.
    pub method: Option<String>,
    /// Form fields, each passed as `-f key=value` (string-typed on the wire).
    pub fields: Option<std::collections::BTreeMap<String, String>>,
    /// Raw JSON request body, piped to gh via `--input -`. Mutually exclusive
    /// with fields (gh rejects the combination).
    pub body: Option<Value>,
    /// jq expression gh applies to the response (`--jq`); keeps large
    /// responses small. It works on the response alone: the words `env` and
    /// `$ENV` are refused, also in a string, and a field of that name is `.env`.
    pub jq: Option<Program>,
    /// Follow pagination to the end (`--paginate`); combine with jq.
    pub paginate: Option<bool>,
    /// Per-call timeout in ms, clamped to the configured max_timeout_ms.
    pub timeout_ms: Option<u64>,
}

pub fn api_args(r: &ApiRequest) -> Vec<String> {
    let mut a = argv(["api", r.path.as_str()]);
    push_opt(&mut a, "-X", r.method.as_deref());
    if let Some(fields) = &r.fields {
        for (k, v) in fields {
            a.push("-f".to_string());
            a.push(format!("{k}={v}"));
        }
    }
    if r.body.is_some() {
        a.push("--input".to_string());
        a.push("-".to_string());
    }
    push_opt(&mut a, "--jq", r.jq.as_ref().map(Program::as_str));
    if r.paginate == Some(true) {
        a.push("--paginate".to_string());
    }
    a
}

/// gh's own groups, where the same verbs change nothing on GitHub. Another
/// first word is somebody's own command.
const GROUPS: &[&str] = &[
    "pr",
    "issue",
    "repo",
    "run",
    "workflow",
    "release",
    "label",
    "cache",
    "project",
    "gist",
    "org",
    "ruleset",
    "secret",
    "variable",
    "extension",
    "alias",
    "config",
];
const READS: &[&str] = &[
    "list", "view", "status", "diff", "checks", "watch", "download", "checkout",
];

/// Whether a gh command can change something on GitHub: every one that is not
/// known to only read. An agent that looks around costs the screens nothing.
fn writes(args: &[String]) -> bool {
    if args.first().is_some_and(|w| w == "api") {
        return api_writes(args);
    }
    let mut words: Vec<&str> = Vec::new();
    // Before the verb, gh takes the word after a flag for its value.
    for part in parts(args, |_| Takes::Value) {
        match part {
            Part::Word(w) => words.push(w),
            Part::Flag { .. } if words.len() >= 2 => break,
            Part::Flag { .. } => {}
        }
    }
    match words.as_slice() {
        [] => false,
        [
            "search" | "status" | "browse" | "auth" | "help" | "version" | "completion",
            ..,
        ] => false,
        ["repo", "clone", ..] => false,
        [group, verb, ..] => !(GROUPS.contains(group) && READS.contains(verb)),
        _ => true,
    }
}

/// `gh api` posts as soon as it has a field or a body, unless it is told the
/// method: anything but a GET may write. GraphQL is always a POST: there it is
/// a read only when its words are here and none of them is `mutation`.
fn api_writes(args: &[String]) -> bool {
    let mut method = None;
    let mut sends = false;
    let mut graphql = false;
    let mut queries = Vec::new();
    for part in parts(args, of_api) {
        let (name, value) = match part {
            Part::Word(w) => {
                graphql |= w.trim_start_matches('/') == "graphql";
                continue;
            }
            Part::Flag { name, value, .. } => (name, value.unwrap_or_default()),
        };
        match name.as_str() {
            "-X" | "--method" => method = Some(value),
            "--input" => {
                sends = true;
                queries.push("mutation");
            }
            "-f" | "--raw-field" | "-F" | "--field" => {
                sends = true;
                if let Some(query) = value.strip_prefix("query=") {
                    // `@` names a file.
                    let away = query.starts_with('@');
                    queries.push(if away { "mutation" } else { query });
                }
            }
            _ => {}
        }
    }
    if graphql {
        return queries.is_empty() || queries.iter().any(|q| q.contains("mutation"));
    }
    match method {
        Some(method) => !method.eq_ignore_ascii_case("GET"),
        None => sends,
    }
}

pub(crate) fn register(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let c = cell.clone();
    let em = emitter.clone();
    iii.register_function(
        EXEC_ID,
        RegisterFunction::new_async(move |req: ExecRequest| {
            let cell = c.clone();
            let emitter = em.clone();
            async move {
                let args_summary = events::summarize_args(&req.args);
                let repo = events::repo_from_args(&req.args);
                let wrote = writes(&req.args);
                events::run_and_emit(&emitter, EXEC_ID, args_summary, repo, wrote, async move {
                    let cfg = cell.read().await.clone();
                    let out = gh::run(&cfg, &req.args, req.stdin, req.timeout_ms).await;
                    if wrote {
                        let printed = out.as_ref().map_or("", |out| out.stdout.as_str());
                        crate::items::wrote(&req.args, printed);
                    }
                    out.map_err(Error::from)
                })
                .await
            }
        })
        .description(EXEC_DESC)
        .metadata(titles::metadata(EXEC_ID)),
    );

    let c = cell.clone();
    let em = emitter.clone();
    iii.register_function(
        API_ID,
        RegisterFunction::new_async(move |req: ApiRequest| {
            let cell = c.clone();
            let emitter = em.clone();
            async move {
                let args = api_args(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                let wrote = writes(&args);
                events::run_and_emit(&emitter, API_ID, args_summary, repo, wrote, async move {
                    let cfg = cell.read().await.clone();
                    let stdin = match &req.body {
                        Some(v) => Some(serde_json::to_string(v).map_err(|e| {
                            Error::Handler(format!("github::api: body does not serialize: {e}"))
                        })?),
                        None => None,
                    };
                    let out = gh::run(&cfg, &args, stdin, req.timeout_ms)
                        .await
                        .map_err(Error::from)?;
                    if wrote {
                        crate::items::wrote(&args, "");
                    }
                    let out = expect_ok(API_ID, out, OK)?;
                    if out.stdout_truncated {
                        return Err(Error::Handler(
                            "github::api: response exceeded max_output_bytes and was truncated; \
                             narrow it with jq, paginate less, or raise the cap"
                                .to_string(),
                        ));
                    }
                    Ok::<_, Error>(ValueResponse {
                        value: parse_api_stdout(&out.stdout),
                    })
                })
                .await
            }
        })
        .description(API_DESC)
        .metadata(titles::metadata(API_ID)),
    );
}

/// gh api output: empty (204s) → null; JSON → parsed; anything else (a --jq
/// raw-string result) → the raw text as a JSON string.
fn parse_api_stdout(stdout: &str) -> Value {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Value::Null;
    }
    serde_json::from_str(trimmed).unwrap_or_else(|_| Value::String(trimmed.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn api_maps_method_fields_body_jq_paginate() {
        let r: ApiRequest = serde_json::from_value(json!({
            "path": "repos/o/r/issues",
            "method": "POST",
            "fields": { "title": "t", "body": "b" },
            "jq": ".url",
            "paginate": true
        }))
        .unwrap();
        assert_eq!(
            api_args(&r),
            vec![
                "api",
                "repos/o/r/issues",
                "-X",
                "POST",
                "-f",
                "body=b",
                "-f",
                "title=t",
                "--jq",
                ".url",
                "--paginate",
            ]
        );
    }

    #[test]
    fn a_command_that_only_reads_is_told_from_one_that_writes() {
        let told = |line: &str| writes(&line.split(' ').map(str::to_string).collect::<Vec<_>>());
        for line in [
            "pr list -R o/r",
            "pr -R o/r view 7 --comments",
            "pr checks 7 --watch",
            "issue status",
            "run view 9 --log-failed",
            "search prs cart",
            "auth status",
            "api user",
            "api repos/o/r/pulls --paginate",
            "api repos/o/r/issues -X GET -f state=all",
            "api -XGET repos/o/r/issues -f state=all",
            "api repos/o/r/issues --method=GET -f state=all",
            "api graphql -f query={viewer{login}}",
            "api graphql -fquery={viewer{login}} -F n=@number.txt",
            "api -iXGET repos/o/r/issues -fstate=all",
            "api repos/o/r/issues -ftitle=x --method get",
            "api repos/o/r -q -f",
            "pr -Ro/r list",
            "repo clone o/r",
            "--version",
        ] {
            assert!(!told(line), "{line}");
        }
        for line in [
            "pr merge 7",
            "pr edit 7 --add-label x",
            "issue close 7",
            "run rerun 9",
            "label create x",
            "label clone o/r",
            "pr comment 7 --body --help",
            "secret set X",
            "pr-artifact publish 7 a.md",
            "co 7",
            "api repos/o/r/issues -f title=x",
            "api -X DELETE repos/o/r/labels/x",
            "api -XPATCH repos/o/r",
            "api repos/o/r/pulls/7/reviews --input -",
            "api graphql -f query=mutation{x}",
            "api graphql --input -",
            "api graphql -F query=@write.graphql",
            "api graphql -f=query=mutation{x}",
            "api graphql -f owner=o",
            "api repos/o/r/issues -ftitle=x",
            "api repos/o/r/issues -Ftitle=x",
            "api repos/o/r/issues -f=title=x",
            "api repos/o/r/issues -if title=x",
            "api repos/o/r/issues --field=title=x",
            "api repos/o/r/issues --raw-field title=x",
            "api repos/o/r/issues --input=body.json",
            "api -iXPOST repos/o/r/issues",
            "api -X=POST repos/o/r/issues",
            // Whatever is not a GET, known here or not.
            "api -X LOCK repos/o/r/issues/7",
            "api repos/o/r/issues -t -XGET -f title=x",
            // gh takes the word after a flag it doesn't know yet for its value.
            "pr --title list edit 7",
            // Somebody's own command.
            "deploy list",
        ] {
            assert!(told(line), "{line}");
        }
    }

    #[test]
    fn api_refuses_a_program_that_reads_the_environment() {
        for jq in ["env.X", "$ENV.X"] {
            let refusal =
                serde_json::from_value::<ApiRequest>(json!({ "path": "rate_limit", "jq": jq }))
                    .unwrap_err();
            assert!(refusal.to_string().contains(".env"), "{jq}");
        }
    }

    #[test]
    fn api_body_pipes_via_input_dash() {
        let r: ApiRequest = serde_json::from_value(json!({
            "path": "repos/o/r/labels",
            "body": { "name": "bug" }
        }))
        .unwrap();
        assert_eq!(
            api_args(&r),
            vec!["api", "repos/o/r/labels", "--input", "-"]
        );
    }

    #[test]
    fn api_stdout_parsing_covers_empty_json_and_raw() {
        assert_eq!(parse_api_stdout(""), Value::Null);
        assert_eq!(parse_api_stdout("{\"a\":1}"), json!({"a": 1}));
        assert_eq!(
            parse_api_stdout("plain jq line\n"),
            Value::String("plain jq line".to_string())
        );
    }
}
