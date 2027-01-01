//! Registration: shared response types, the generic register helpers that
//! keep ~30 thin gh wrappers non-repetitive, and the wire-surface catalog
//! golden-tested in `tests/schemas.rs`.

pub mod actions;
mod agent_credits;
pub mod attention;
pub mod comments;
pub mod commits;
pub mod gist;
pub mod info;
pub mod issue;
pub mod lines;
mod merge_message;
pub mod passthrough;
pub mod people;
pub mod pr;
pub mod pulls;
pub mod release;
pub mod repo;
pub mod search;
pub mod stack;
pub mod steps;
pub mod work;
pub mod writes;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::events::{self, CalledEmitter};
use crate::gh::{self, GhError, GhOutcome};
use crate::items::format::Kind;
use crate::titles;
use crate::webhooks::merged;

/// Exit codes that mean "the gh operation succeeded" for most commands.
const OK: &[i32] = &[0];
/// `gh pr checks` exit codes are data: 0 = all passed, 1 = some failed,
/// 8 = some pending. Only other codes are real failures.
const CHECKS_OK: &[i32] = &[0, 1, 8];

/// Parsed `--json` output of a gh command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ValueResponse {
    /// The JSON gh printed for the requested `--json` fields.
    pub value: Value,
}

/// Trimmed stdout of a mutating gh command (gh prints the created/updated
/// URL or a confirmation line; some commands print nothing).
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct TextResponse {
    /// gh's stdout, trimmed.
    pub output: String,
    /// What gh warned about although it ended well, e.g. "Pull request
    /// acme/shop#482 was already merged".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// True when this call changed nothing, since it was so already: `note`
    /// says what. A comment sent with it is not on GitHub.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
}

impl TextResponse {
    /// The answer of a command that ended well. gh also does when there was
    /// nothing left for it to do, and says so with a warning alone.
    pub(crate) fn of(out: &GhOutcome) -> Self {
        let output = out.stdout.trim().to_string();
        let warned: Vec<&str> = out
            .stderr
            .lines()
            .filter_map(|l| l.trim().strip_prefix("! "))
            .collect();
        let unchanged = output.is_empty()
            && warned
                .iter()
                .any(|l| l.contains(" is already ") || l.contains(" was already "));
        Self {
            output,
            note: (!warned.is_empty()).then(|| warned.join("\n")),
            unchanged,
        }
    }

    /// Of a call whose answer is only what it printed.
    fn printed(output: String) -> Self {
        Self {
            output,
            note: None,
            unchanged: false,
        }
    }
}

/// `github::pr::diff` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DiffResponse {
    /// The unified diff as printed by `gh pr diff`.
    pub diff: String,
    /// True when the diff exceeded the capture cap and was cut off.
    pub truncated: bool,
}

/// Lift a completed invocation into "the gh operation succeeded": a timeout
/// becomes `Error::Remote("timeout")`; an exit code outside `ok_codes` becomes
/// `Error::Handler` carrying gh's stderr (that's where gh explains auth
/// failures and 404s), and GitHub's reason, which `gh api` leaves on stdout.
fn expect_ok(id: &str, out: GhOutcome, ok_codes: &[i32]) -> Result<GhOutcome, Error> {
    if out.timed_out {
        return Err(GhError::timeout(out.duration_ms).into());
    }
    let why = || match crate::reads::gh::reason(&out) {
        Some(reason) => format!("{}: {reason}", out.stderr.trim()),
        None => out.stderr.trim().to_string(),
    };
    match out.exit_code {
        Some(code) if ok_codes.contains(&code) => Ok(out),
        Some(_) if out.stderr.contains("Head branch was modified") => {
            Err(GhError::new(writes::HEAD_MOVED, out.stderr.trim()).into())
        }
        Some(code) => Err(Error::Handler(format!("{id}: gh exited {code}: {}", why()))),
        None => Err(Error::Handler(format!(
            "{id}: {}: {}",
            steps::KILLED,
            out.stderr.trim()
        ))),
    }
}

/// Parse gh's stdout as JSON. Empty stdout parses to `null` (some commands
/// print nothing on success); truncated stdout is an error — a cut-off JSON
/// document would parse to garbage or fail confusingly.
fn parse_stdout(id: &str, out: &GhOutcome) -> Result<Value, Error> {
    if out.stdout_truncated {
        return Err(Error::Handler(format!(
            "{id}: gh output exceeded max_output_bytes and was truncated; \
             lower --limit, raise the cap, or use github::exec"
        )));
    }
    let trimmed = out.stdout.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(trimmed).map_err(|e| {
        let head: String = trimmed.chars().take(200).collect();
        Error::Handler(format!("{id}: unexpected non-JSON gh output ({e}): {head}"))
    })
}

/// Register a curated wrapper whose stdout is `--json` output: typed request
/// → pure argv builder → bounded gh run → parsed `ValueResponse`. Every call
/// calls `github::on-called` fire-and-forget via [`events::run_and_emit`];
/// the wrapped behavior and response are unchanged.
fn register_json<Req>(
    iii: &IIIClient,
    cell: &ConfigCell,
    emitter: &CalledEmitter,
    id: &'static str,
    desc: &'static str,
    ok_codes: &'static [i32],
    build: fn(&Req) -> Vec<String>,
) where
    Req: serde::de::DeserializeOwned + JsonSchema + Send + 'static,
{
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args = build(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(&emitter, id, args_summary, repo, false, async move {
                    let cfg = cell.read().await.clone();
                    let out = gh::run(&cfg, &args, None, None)
                        .await
                        .map_err(Error::from)?;
                    let out = expect_ok(id, out, ok_codes)?;
                    let value = parse_stdout(id, &out)?;
                    Ok::<_, Error>(ValueResponse { value })
                })
                .await
            }
        })
        .description(desc)
        .metadata(titles::metadata(id)),
    );
}

/// Register a curated wrapper for a mutating command: typed request → pure
/// argv builder → bounded gh run → trimmed stdout as `TextResponse`.
fn register_text<Req>(
    iii: &IIIClient,
    cell: &ConfigCell,
    emitter: &CalledEmitter,
    id: &'static str,
    desc: &'static str,
    build: fn(&Req) -> Vec<String>,
) where
    Req: serde::de::DeserializeOwned + JsonSchema + Send + 'static,
{
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args = build(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(&emitter, id, args_summary, repo, true, async move {
                    let cfg = cell.read().await.clone();
                    let out = gh::run(&cfg, &args, None, None)
                        .await
                        .map_err(Error::from)?;
                    // Even a failed one may have written something.
                    crate::items::wrote(&args, &out.stdout);
                    let out = expect_ok(id, out, OK)?;
                    Ok::<_, Error>(TextResponse::of(&out))
                })
                .await
            }
        })
        .description(desc)
        .metadata(titles::metadata(id)),
    );
}

/// `github::pr::diff` is hand-registered: its response is the raw diff, with
/// the truncation flag surfaced instead of erroring (a cut-off diff is still
/// useful, unlike cut-off JSON).
fn register_diff(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        pr::DIFF_ID,
        RegisterFunction::new_async(move |req: pr::DiffRequest| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args = pr::diff_args(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(
                    &emitter,
                    pr::DIFF_ID,
                    args_summary,
                    repo,
                    false,
                    async move {
                        let cfg = cell.read().await.clone();
                        let out = gh::run(&cfg, &args, None, None)
                            .await
                            .map_err(Error::from)?;
                        let out = expect_ok(pr::DIFF_ID, out, OK)?;
                        Ok::<_, Error>(DiffResponse {
                            truncated: out.stdout_truncated,
                            diff: out.stdout,
                        })
                    },
                )
                .await
            }
        })
        .description(pr::DIFF_DESC)
        .metadata(titles::metadata(pr::DIFF_ID)),
    );
}

/// `github::pr::attention` is hand-registered: it makes two gh calls (the
/// checks, then one GraphQL read, read again once while GitHub still computes
/// the merge state) inside one `run_and_emit`, and returns a typed verdict
/// instead of gh's output.
fn register_attention(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        attention::ATTENTION_ID,
        RegisterFunction::new_async(move |req: attention::AttentionRequest| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args = attention::checks_args(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(
                    &emitter,
                    attention::ATTENTION_ID,
                    args_summary,
                    repo,
                    false,
                    async move {
                        let cfg = cell.read().await.clone();
                        attention::attention(&cfg, &req).await
                    },
                )
                .await
            }
        })
        .description(attention::ATTENTION_DESC)
        .metadata(titles::metadata(attention::ATTENTION_ID)),
    );
}

/// `github::pr::merge`. What the caller saw, the commit and the branch it goes
/// into, is looked at right before gh runs: with a watch only once nothing else
/// happens to that. `clean`: without the lines agents write about themselves.
pub(crate) async fn merge(
    cfg: &Arc<Config>,
    mut req: pr::MergeRequest,
    clean: bool,
) -> Result<pr::MergeResponse, Error> {
    if req.head_sha.is_none() {
        return Err(writes::head_needed(cfg, &req).await);
    }
    req.head_sha = writes::whole_commit("head_sha", req.head_sha.as_deref())?;
    pulls::takes_message(&req)?;
    let watch = req.watch_id.take();
    let watch = watch.map(|id| (id, req.repo.clone(), req.number));
    let cfg = cfg.clone();
    let merge = async move {
        let pull = writes::may_go_in(&cfg, &req, clean).await?;
        let removed = pull.is_some_and(|p| merge_message::apply(&mut req, &p));
        let args = pr::merge_args(&req);
        let out = gh::run(&cfg, &args, None, None)
            .await
            .map_err(Error::from)?;
        crate::items::wrote(&args, &out.stdout);
        let out = expect_ok(pr::MERGE_ID, out, OK)?;
        Ok::<_, Error>((TextResponse::of(&out), removed))
    };
    let ((text, removed), watch) = match watch {
        Some(watch) => merged::through(watch, merge).await?,
        None => (merge.await?, None),
    };
    Ok(pr::MergeResponse {
        text,
        agent_credits_removed: removed.then_some(true),
        watch,
    })
}

/// It is hand-registered, since it can refuse.
fn register_merge(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    let client = iii.clone();
    iii.register_function(
        pr::MERGE_ID,
        RegisterFunction::new_async(move |req: pr::MergeRequest| {
            let cell = cell.clone();
            let client = client.clone();
            let emitter = emitter.clone();
            async move {
                let args = pr::merge_args(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(
                    &emitter,
                    pr::MERGE_ID,
                    args_summary,
                    repo,
                    true,
                    async move {
                        let cfg = cell.read().await.clone();
                        // Asked before the watch is held: it can take seconds.
                        let clean =
                            req.head_sha.is_some() && merge_message::enabled(&client, &req).await;
                        merge(&cfg, req, clean).await
                    },
                )
                .await
            }
        })
        .description(pr::MERGE_DESC)
        .metadata(titles::metadata(pr::MERGE_ID)),
    );
}

/// `github::pr::review` is hand-registered: with a commit or comments on lines
/// it is a REST call with a JSON body, without them `gh pr review` as before.
fn register_review(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        pr::REVIEW_ID,
        RegisterFunction::new_async(move |req: pr::ReviewRequest| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let comments = req.comments.as_deref().unwrap_or_default();
                let by_line = comments.iter().any(|comment| comment.on.is_some());
                let comments = comments.len();
                let args = pr::review_args(&req);
                let mut args_summary = events::summarize_args(&args);
                if comments > 0 {
                    args_summary.push_str(&format!(" ({comments} on lines)"));
                }
                let repo = events::repo_from_args(&args);
                events::run_and_emit(
                    &emitter,
                    pr::REVIEW_ID,
                    args_summary,
                    repo,
                    true,
                    async move {
                        let cfg = cell.read().await.clone();
                        let output = if comments == 0 && req.commit_sha.is_none() {
                            let out = gh::run(&cfg, &args, None, None)
                                .await
                                .map_err(Error::from)?;
                            expect_ok(pr::REVIEW_ID, out, OK).map(|out| TextResponse::of(&out))
                        } else {
                            let sent = writes::review(&cfg, &req).await;
                            sent.map(TextResponse::printed).map_err(|e| {
                                if by_line {
                                    crate::reads::gh::coded(e)
                                } else {
                                    e
                                }
                            })
                        };
                        crate::items::wrote(&args, "");
                        output
                    },
                )
                .await
            }
        })
        .description(pr::REVIEW_DESC)
        .metadata(titles::metadata(pr::REVIEW_ID)),
    );
}

/// `github::run::rerun`. A call that names no run or job, or both, is refused before
/// anything counts as written.
pub(crate) async fn rerun(
    cfg: &Config,
    r: &actions::RunRerunRequest,
) -> Result<TextResponse, Error> {
    actions::may_rerun(r)?;
    let args = actions::run_rerun_args(r);
    let out = gh::run(cfg, &args, None, None).await.map_err(Error::from)?;
    // Even a failed one may have written something.
    crate::items::wrote(&args, &out.stdout);
    let out = expect_ok(actions::RUN_RERUN_ID, out, OK)?;
    Ok(TextResponse::of(&out))
}

/// It is hand-registered, since it can refuse.
fn register_rerun(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        actions::RUN_RERUN_ID,
        RegisterFunction::new_async(move |req: actions::RunRerunRequest| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args = actions::run_rerun_args(&req);
                let args_summary = events::summarize_args(&args);
                let repo = events::repo_from_args(&args);
                events::run_and_emit(
                    &emitter,
                    actions::RUN_RERUN_ID,
                    args_summary,
                    repo,
                    true,
                    async move {
                        let cfg = cell.read().await.clone();
                        rerun(&cfg, &req).await
                    },
                )
                .await
            }
        })
        .description(actions::RUN_RERUN_DESC)
        .metadata(titles::metadata(actions::RUN_RERUN_ID)),
    );
}

/// `github::pr::viewed` is hand-registered: a mutation takes the pull
/// request's node id, which a read gives first.
fn register_viewed(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        writes::VIEWED_ID,
        RegisterFunction::new_async(move |req: writes::ViewedRequest| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let args_summary = format!(
                    "#{} {} {}",
                    req.number,
                    req.path,
                    if req.viewed { "viewed" } else { "not viewed" }
                );
                let repo = Some(req.repo.as_str().to_string());
                events::run_and_emit(
                    &emitter,
                    writes::VIEWED_ID,
                    args_summary,
                    repo,
                    true,
                    async move {
                        let cfg = cell.read().await.clone();
                        let output = writes::viewed(&cfg, &req).await;
                        crate::reads::forget();
                        output.map(TextResponse::printed)
                    },
                )
                .await
            }
        })
        .description(writes::VIEWED_DESC)
        .metadata(titles::metadata(writes::VIEWED_ID)),
    );
}

/// What others hear of a write.
struct About {
    /// In the feed of `github::on-called`.
    summary: String,
    repo: String,
    /// The items it changes, for the pages that show them. Empty for a branch
    /// or a commit.
    items: Vec<(Kind, u64)>,
}

/// A write that is more than one gh run: its answer has a shape of its own.
fn register_write<Req, Resp, F, Fut>(
    iii: &IIIClient,
    cell: &ConfigCell,
    emitter: &CalledEmitter,
    (id, desc): (&'static str, &'static str),
    about: fn(&Req) -> About,
    write: F,
) where
    Req: serde::de::DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Config>, Req) -> Fut + Copy + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send,
{
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            async move {
                let About {
                    summary,
                    repo,
                    items,
                } = about(&req);
                let place = repo.clone();
                events::run_and_emit(&emitter, id, summary, Some(repo), true, async move {
                    let cfg = cell.read().await.clone();
                    let done = write(cfg, req).await;
                    // Even a failed one may have written something.
                    crate::items::wrote_in(&place, items);
                    done
                })
                .await
            }
        })
        .description(desc)
        .metadata(titles::metadata(id)),
    );
}

/// Register every `github::*` function. Keep in lockstep with [`catalog`].
/// `emitter` is threaded into each register helper so every call is followed
/// by a `github::on-called` call without hand-editing the individual handlers.
pub fn register_all(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    register_json(
        iii,
        cell,
        emitter,
        pr::LIST_ID,
        pr::LIST_DESC,
        OK,
        pr::list_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        pr::VIEW_ID,
        pr::VIEW_DESC,
        OK,
        pr::view_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        pr::CREATE_ID,
        pr::CREATE_DESC,
        pr::create_args,
    );
    register_merge(iii, cell, emitter);
    register_text(
        iii,
        cell,
        emitter,
        pr::COMMENT_ID,
        pr::COMMENT_DESC,
        pr::comment_args,
    );
    register_review(iii, cell, emitter);
    register_diff(iii, cell, emitter);
    register_json(
        iii,
        cell,
        emitter,
        pr::CHECKS_ID,
        pr::CHECKS_DESC,
        CHECKS_OK,
        pr::checks_args,
    );
    register_attention(iii, cell, emitter);
    register_text(
        iii,
        cell,
        emitter,
        attention::REPLY_ID,
        attention::REPLY_DESC,
        attention::reply_args,
    );

    register_json(
        iii,
        cell,
        emitter,
        issue::LIST_ID,
        issue::LIST_DESC,
        OK,
        issue::list_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        issue::VIEW_ID,
        issue::VIEW_DESC,
        OK,
        issue::view_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        issue::CREATE_ID,
        issue::CREATE_DESC,
        issue::create_args,
    );
    register_write(
        iii,
        cell,
        emitter,
        (issue::EDIT_ID, issue::EDIT_DESC),
        |r: &issue::EditRequest| About {
            summary: events::summarize_args(&issue::edit_args(r)),
            repo: r.repo.as_str().into(),
            items: vec![(Kind::Issue, r.number)],
        },
        |cfg, r| async move { people::edit_issue(&cfg, &r).await },
    );
    register_text(
        iii,
        cell,
        emitter,
        issue::COMMENT_ID,
        issue::COMMENT_DESC,
        issue::comment_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        issue::CLOSE_ID,
        issue::CLOSE_DESC,
        issue::close_args,
    );

    register_json(
        iii,
        cell,
        emitter,
        repo::VIEW_ID,
        repo::VIEW_DESC,
        OK,
        repo::view_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        repo::LIST_ID,
        repo::LIST_DESC,
        OK,
        repo::list_args,
    );

    register_json(
        iii,
        cell,
        emitter,
        actions::RUN_LIST_ID,
        actions::RUN_LIST_DESC,
        OK,
        actions::run_list_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        actions::RUN_VIEW_ID,
        actions::RUN_VIEW_DESC,
        OK,
        actions::run_view_args,
    );
    register_rerun(iii, cell, emitter);
    register_text(
        iii,
        cell,
        emitter,
        actions::RUN_CANCEL_ID,
        actions::RUN_CANCEL_DESC,
        actions::run_cancel_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        actions::WORKFLOW_LIST_ID,
        actions::WORKFLOW_LIST_DESC,
        OK,
        actions::workflow_list_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        actions::WORKFLOW_RUN_ID,
        actions::WORKFLOW_RUN_DESC,
        actions::workflow_run_args,
    );

    register_json(
        iii,
        cell,
        emitter,
        release::LIST_ID,
        release::LIST_DESC,
        OK,
        release::list_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        release::VIEW_ID,
        release::VIEW_DESC,
        OK,
        release::view_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        release::CREATE_ID,
        release::CREATE_DESC,
        release::create_args,
    );

    register_json(
        iii,
        cell,
        emitter,
        search::REPOS_ID,
        search::REPOS_DESC,
        OK,
        search::repos_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        search::ISSUES_ID,
        search::ISSUES_DESC,
        OK,
        search::issues_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        search::PRS_ID,
        search::PRS_DESC,
        OK,
        search::prs_args,
    );
    register_json(
        iii,
        cell,
        emitter,
        search::CODE_ID,
        search::CODE_DESC,
        OK,
        search::code_args,
    );

    gist::register(iii, cell, emitter);

    passthrough::register(iii, cell, emitter);
    info::register(iii);

    register_text(
        iii,
        cell,
        emitter,
        issue::REOPEN_ID,
        issue::REOPEN_DESC,
        issue::reopen_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        writes::DISMISS_ID,
        writes::DISMISS_DESC,
        writes::dismiss_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        writes::DISABLE_AUTO_ID,
        writes::DISABLE_AUTO_DESC,
        writes::disable_auto_args,
    );
    register_text(
        iii,
        cell,
        emitter,
        writes::REVERT_ID,
        writes::REVERT_DESC,
        writes::revert_args,
    );
    register_write(
        iii,
        cell,
        emitter,
        (stack::ID, stack::DESC),
        |r: &stack::StackRequest| About {
            summary: format!("#{} stack", r.number),
            repo: r.repo.as_str().into(),
            items: vec![(Kind::PullRequest, r.number)],
        },
        |cfg, r| async move { stack::link(&cfg, &r).await.map_err(crate::reads::gh::coded) },
    );
    register_viewed(iii, cell, emitter);
    register_write(
        iii,
        cell,
        emitter,
        (commits::BRANCH_ID, commits::BRANCH_DESC),
        |r: &commits::BranchRequest| About {
            summary: r.about(),
            repo: r.repo.as_str().into(),
            items: Vec::new(),
        },
        |cfg, r| async move { commits::branch(&cfg, &r).await },
    );
    register_write(
        iii,
        cell,
        emitter,
        (commits::COMMIT_ID, commits::COMMIT_DESC),
        |r: &commits::CommitRequest| About {
            summary: r.about(),
            repo: r.repo.as_str().into(),
            items: Vec::new(),
        },
        |cfg, r| async move { commits::commit(&cfg, &r).await },
    );
    register_write(
        iii,
        cell,
        emitter,
        (writes::READY_ID, writes::READY_DESC),
        |r: &writes::ReadyRequest| About {
            summary: r.about(),
            repo: r.repo.as_str().into(),
            items: vec![(Kind::PullRequest, r.number)],
        },
        |cfg, r| async move { writes::ready(&cfg, &r).await },
    );
    work::register(iii, cell, emitter);
}

// ---- argv-building helpers (pure; shared by the group modules) ----

/// Start an argv from static parts.
pub(crate) fn argv<const N: usize>(parts: [&str; N]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// Push `flag value` when the value is present.
pub(crate) fn push_opt(a: &mut Vec<String>, flag: &str, v: Option<impl std::fmt::Display>) {
    if let Some(v) = v {
        a.push(flag.to_string());
        a.push(v.to_string());
    }
}

/// Push a bare `flag` when the option is `Some(true)`.
pub(crate) fn push_bool(a: &mut Vec<String>, flag: &str, v: Option<bool>) {
    if v == Some(true) {
        a.push(flag.to_string());
    }
}

/// Push `flag value` once per element, for a flag that takes a list: gh reads
/// each value as a row of a CSV file, where a comma ends a name.
pub(crate) fn push_each(a: &mut Vec<String>, flag: &str, vs: &Option<Vec<String>>) {
    for v in vs.iter().flatten() {
        a.push(flag.to_string());
        a.push(if v.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", v.replace('"', "\"\""))
        } else {
            v.clone()
        });
    }
}

// ---- wire-surface catalog ----

/// One function's complete agent-facing wire surface: id, registration
/// description, and the schemars-derived request/response schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Schema generation MUST mirror iii-sdk's internal `json_schema_for`
/// (`SchemaSettings::draft07()` on the handler's request/response types):
/// `RegisterFunction::new_async` auto-extracts schemas from the SAME structs
/// referenced here, with the same schemars 0.8 generator settings, so a
/// catalog snapshot pins exactly what registration emits.
fn schema_of<T: JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

pub(crate) fn spec<Req: JsonSchema, Resp: JsonSchema>(
    function_id: &'static str,
    description: &'static str,
) -> FunctionSpec {
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with [`register_all`].
/// `github::on-config-change` and `github::on-secret-change` are internal and
/// deliberately not listed.
pub fn catalog() -> Vec<FunctionSpec> {
    let mut all = vec![
        spec::<pr::ListRequest, ValueResponse>(pr::LIST_ID, pr::LIST_DESC),
        spec::<pr::ViewRequest, ValueResponse>(pr::VIEW_ID, pr::VIEW_DESC),
        spec::<pr::CreateRequest, TextResponse>(pr::CREATE_ID, pr::CREATE_DESC),
        spec::<pr::EditRequest, TextResponse>(pr::EDIT_ID, pr::EDIT_DESC),
        spec::<pr::MergeRequest, pr::MergeResponse>(pr::MERGE_ID, pr::MERGE_DESC),
        spec::<pr::CommentRequest, TextResponse>(pr::COMMENT_ID, pr::COMMENT_DESC),
        spec::<pr::ReviewRequest, TextResponse>(pr::REVIEW_ID, pr::REVIEW_DESC),
        spec::<pr::DiffRequest, DiffResponse>(pr::DIFF_ID, pr::DIFF_DESC),
        spec::<pr::ChecksRequest, ValueResponse>(pr::CHECKS_ID, pr::CHECKS_DESC),
        spec::<attention::AttentionRequest, attention::AttentionResponse>(
            attention::ATTENTION_ID,
            attention::ATTENTION_DESC,
        ),
        spec::<attention::ReplyRequest, TextResponse>(attention::REPLY_ID, attention::REPLY_DESC),
        spec::<issue::ListRequest, ValueResponse>(issue::LIST_ID, issue::LIST_DESC),
        spec::<issue::ViewRequest, ValueResponse>(issue::VIEW_ID, issue::VIEW_DESC),
        spec::<issue::CreateRequest, TextResponse>(issue::CREATE_ID, issue::CREATE_DESC),
        spec::<issue::EditRequest, TextResponse>(issue::EDIT_ID, issue::EDIT_DESC),
        spec::<issue::CommentRequest, TextResponse>(issue::COMMENT_ID, issue::COMMENT_DESC),
        spec::<issue::CloseRequest, TextResponse>(issue::CLOSE_ID, issue::CLOSE_DESC),
        spec::<repo::ViewRequest, ValueResponse>(repo::VIEW_ID, repo::VIEW_DESC),
        spec::<repo::ListRequest, ValueResponse>(repo::LIST_ID, repo::LIST_DESC),
        spec::<actions::RunListRequest, ValueResponse>(
            actions::RUN_LIST_ID,
            actions::RUN_LIST_DESC,
        ),
        spec::<actions::RunViewRequest, ValueResponse>(
            actions::RUN_VIEW_ID,
            actions::RUN_VIEW_DESC,
        ),
        spec::<actions::RunRerunRequest, TextResponse>(
            actions::RUN_RERUN_ID,
            actions::RUN_RERUN_DESC,
        ),
        spec::<actions::RunCancelRequest, TextResponse>(
            actions::RUN_CANCEL_ID,
            actions::RUN_CANCEL_DESC,
        ),
        spec::<actions::WorkflowListRequest, ValueResponse>(
            actions::WORKFLOW_LIST_ID,
            actions::WORKFLOW_LIST_DESC,
        ),
        spec::<actions::WorkflowRunRequest, TextResponse>(
            actions::WORKFLOW_RUN_ID,
            actions::WORKFLOW_RUN_DESC,
        ),
        spec::<release::ListRequest, ValueResponse>(release::LIST_ID, release::LIST_DESC),
        spec::<release::ViewRequest, ValueResponse>(release::VIEW_ID, release::VIEW_DESC),
        spec::<release::CreateRequest, TextResponse>(release::CREATE_ID, release::CREATE_DESC),
        spec::<search::ReposRequest, ValueResponse>(search::REPOS_ID, search::REPOS_DESC),
        spec::<search::IssuesRequest, ValueResponse>(search::ISSUES_ID, search::ISSUES_DESC),
        spec::<search::PrsRequest, ValueResponse>(search::PRS_ID, search::PRS_DESC),
        spec::<search::CodeRequest, ValueResponse>(search::CODE_ID, search::CODE_DESC),
        spec::<gist::ListRequest, gist::ListResponse>(gist::LIST_ID, gist::LIST_DESC),
        spec::<gist::ViewRequest, gist::ViewResponse>(gist::VIEW_ID, gist::VIEW_DESC),
        spec::<gist::CreateRequest, gist::CreateResponse>(gist::CREATE_ID, gist::CREATE_DESC),
        spec::<gist::EditRequest, gist::EditResponse>(gist::EDIT_ID, gist::EDIT_DESC),
        spec::<gist::DeleteRequest, TextResponse>(gist::DELETE_ID, gist::DELETE_DESC),
        spec::<gist::RevisionsRequest, gist::RevisionsResponse>(
            gist::REVISIONS_ID,
            gist::REVISIONS_DESC,
        ),
        spec::<gist::CommentsRequest, gist::CommentsResponse>(
            gist::COMMENTS_ID,
            gist::COMMENTS_DESC,
        ),
        spec::<gist::CommentRequest, gist::CommentResponse>(gist::COMMENT_ID, gist::COMMENT_DESC),
        spec::<gist::CommentEditRequest, gist::CommentResponse>(
            gist::COMMENT_EDIT_ID,
            gist::COMMENT_EDIT_DESC,
        ),
        spec::<gist::CommentDeleteRequest, TextResponse>(
            gist::COMMENT_DELETE_ID,
            gist::COMMENT_DELETE_DESC,
        ),
        spec::<passthrough::ExecRequest, GhOutcome>(passthrough::EXEC_ID, passthrough::EXEC_DESC),
        spec::<passthrough::ApiRequest, ValueResponse>(passthrough::API_ID, passthrough::API_DESC),
        spec::<info::InfoRequest, info::InfoResponse>(info::INFO_ID, info::INFO_DESC),
        spec::<crate::webhooks::WatchRequest, crate::webhooks::WatchResponse>(
            "github::pr::watch",
            crate::webhooks::WATCH_DESCRIPTION,
        ),
        spec::<crate::webhooks::UnwatchRequest, crate::webhooks::WatchResponse>(
            "github::pr::unwatch",
            "Stop a watch and clean up owned resources. Use confirm_hook_removed only after an admin verifies removal of the blocked repository hook.",
        ),
        spec::<crate::webhooks::WatchId, crate::webhooks::WatchResponse>(
            "github::pr::watch-status",
            "Read persisted snapshot and health without secrets or polling GitHub. Of a watch that has ended it also says why, and in `untold` what was found and nobody was told.",
        ),
        spec::<crate::webhooks::notifications::EventDetailRequest, crate::webhooks::PrEvent>(
            "github::pr::event-detail",
            "Read a retained full webhook event by id without polling GitHub; seven-day bounded retention.",
        ),
        spec::<crate::webhooks::RecoverRequest, crate::webhooks::OperationResponse>(
            "github::pr::recover",
            "Manually reconcile watches and request bounded redelivery of failed owned-hook deliveries.",
        ),
        spec::<
            crate::webhooks::issues::IssueWatchRequest,
            crate::webhooks::issues::IssueWatchResponse,
        >(
            crate::webhooks::issues::WATCH_ID,
            crate::webhooks::issues::WATCH_DESC,
        ),
        spec::<crate::webhooks::WatchId, crate::webhooks::issues::IssueWatchResponse>(
            crate::webhooks::issues::UNWATCH_ID,
            crate::webhooks::issues::UNWATCH_DESC,
        ),
        spec::<crate::webhooks::WatchId, crate::webhooks::issues::IssueWatchResponse>(
            crate::webhooks::issues::STATUS_ID,
            crate::webhooks::issues::STATUS_DESC,
        ),
        spec::<issue::ReopenRequest, TextResponse>(issue::REOPEN_ID, issue::REOPEN_DESC),
        spec::<writes::DismissRequest, TextResponse>(writes::DISMISS_ID, writes::DISMISS_DESC),
        spec::<writes::DisableAutoRequest, TextResponse>(
            writes::DISABLE_AUTO_ID,
            writes::DISABLE_AUTO_DESC,
        ),
        spec::<writes::RevertRequest, TextResponse>(writes::REVERT_ID, writes::REVERT_DESC),
        spec::<stack::StackRequest, stack::StackResponse>(stack::ID, stack::DESC),
        spec::<writes::ViewedRequest, TextResponse>(writes::VIEWED_ID, writes::VIEWED_DESC),
        spec::<commits::BranchRequest, commits::BranchResponse>(
            commits::BRANCH_ID,
            commits::BRANCH_DESC,
        ),
        spec::<commits::CommitRequest, commits::CommitResponse>(
            commits::COMMIT_ID,
            commits::COMMIT_DESC,
        ),
        spec::<writes::ReadyRequest, writes::ReadyResponse>(writes::READY_ID, writes::READY_DESC),
    ];
    all.extend(work::catalog());
    all.extend(crate::reads::catalog());
    all.extend(crate::items::catalog());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended_well(stdout: &str, stderr: &str) -> GhOutcome {
        GhOutcome {
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: stderr.into(),
            duration_ms: 1,
            timed_out: false,
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    /// As gh 2.107 says them, with exit code 0.
    #[test]
    fn a_command_that_did_nothing_says_so() {
        for said in [
            "Pull request acme/shop#482 was already merged",
            "Pull request acme/shop#482 is already queued to merge",
            "Issue acme/shop#478 (Checkout) is already closed",
            "Issue acme/shop#478 (Checkout) is already open",
        ] {
            let r = TextResponse::of(&ended_well("", &format!("! {said}\n")));
            assert_eq!((r.note.as_deref(), r.unchanged), (Some(said), true));
        }
        // Warned, and done.
        let queue = "The merge strategy for main is set by the merge queue";
        let r = TextResponse::of(&ended_well("", &format!("! {queue}\n")));
        assert_eq!((r.note.as_deref(), r.unchanged), (Some(queue), false));
        let r = TextResponse::of(&ended_well("https://github.com/o/r/pull/9\n", ""));
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({ "output": "https://github.com/o/r/pull/9" })
        );
    }
}
