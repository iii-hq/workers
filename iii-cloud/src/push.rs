//! `iii-cloud::handoff::push`: what a fix changed, taken from its worktree to GitHub in one call. It
//! commits the files, sends the fix's own branch, checks and runs it here, and on production opens
//! the pull request once that check is ready. It deploys nothing.
//!
//! The person approves the call by its arguments, so what it would do is compared with them first,
//! and anything else is refused before the first commit. What can be refused so is looked at before they
//! are asked too (`refusal`). A call that repeats finds its own commit, branch and pull request, and goes
//! on from there.
//!
//! What goes is read for secrets before it is sent (`leak`), as nobody may see it first: a commit with
//! one is undone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::check::{
    Picked, Selected, check_and, copies_of_the_folders_changes, fix_branch, is_deployable,
    selected_for,
};
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::handoff::{NOTHING_CHANGED, authorized, every_pair_at, own_worktree, retired};
use crate::leak::{self, Leak, Piece, Secrets, holds_secrets};
use crate::tool::{gh, git};
use crate::types::*;

/// How an agent writes the call, as every text that asks for it says. "With its `push`" had them send
/// the brief's `push` whole, as one argument (D-126).
pub(crate) const ARGUMENTS: &str = "with the arguments `{handoff_id, repository, branch, files, pull_request, message}`, each at the top: a commit `message` of yours, and the others copied out of `push` of `iii-cloud::handoff::brief`";

/// What a fix's agent adds to them. It is apart, as a call without it is a good one.
pub(crate) const CHANGES: &str = "Say what you changed in it too, for the person: `changes: [{what, files, tested}]`, one for each change, where `tested` is the exact command you tested it with after its last edit (run it alone, with no `|` or `;`), `run` when starting the app here is what tests it, or `no`. When you send it again, what you say of a file takes the place of what you said of it before: say all that the whole fix does in it, first what was broken and then what the person asked for since.";

/// The files a refusal names, at most.
const NAMED: usize = 20;

pub async fn push(ctx: &Arc<Ctx>, request: HandoffPushRequest) -> Res<HandoffPushed> {
    // Boxed: whoever awaits it would keep all of it on the stack.
    Box::pin(send_it(ctx, request)).await
}

async fn send_it(ctx: &Arc<Ctx>, request: HandoffPushRequest) -> Res<HandoffPushed> {
    let callers = callers();
    let h = own(ctx, &request.handoff_id, &callers)?;
    let h = crate::project::catches_up(ctx, h).await;
    let copy = its_copy(ctx, &h).await?;
    let (ws, repository) = (copy.sel.workspace.as_path(), copy.repository.as_str());
    let env = environment(ctx, &copy.sel).await?;
    if let Some(why) = nothing_new(ctx, &h, &copy, &request.files).await {
        let why = format!("Nothing was committed or sent. {why}");
        return Err(CloudError::new(NOTHING_CHANGED, why));
    }
    crate::kept::take_in(ctx, &h.id, ws, &env.branch).await;

    as_it_says(&h, repository, &env, &request)?;
    let gh_bin = ctx.config().await.gh_bin.clone();
    let remote = remote_head(ws, &h.branch).await?;
    let lease = may_send(&gh_bin, ws, &h.branch, remote.as_deref()).await?;
    let changed = goes(ctx, &copy, &env, &request).await?;

    // The person may have stopped or paused it while git and iii cloud answered.
    own(ctx, &h.id, &callers)?;
    // They approved this call: with no pull request, it says that they asked for none.
    let none = env.production && !request.pull_request;
    crate::fix::hears(ctx, &h.id, none.then_some(SaidNo::PullRequest));
    let before = head(ws).await?;
    let edited = crate::changes::changed_at(ws, &request.changes);
    let committed = commit(ws, &changed, &request.message).await?;
    let commit = head(ws).await?;
    // The commit itself is read: what it has is what goes, whatever changed while it was made.
    let secrets = Secrets::of(&every_pair_at(ctx, &copy.sel, &copy.folder));
    let compared = [env.branch.as_str(), h.branch.as_str()];
    let now = (commit != before).then_some(commit.as_str());
    let going = leak::going(ws, now).await?;
    if let Err(refusal) = no_secret_value(ws, &secrets, &compared, &going).await {
        if now.is_some() {
            // Its files are changes again, as they were.
            git(ws, &["reset", "--quiet", &before]).await?;
        }
        return Err(refusal);
    }
    let sent = remote.as_deref() != Some(commit.as_str());
    if sent {
        send(ws, &h.branch, &commit, &lease).await?;
    }
    went(ctx, &h.id);
    let h = crate::fix::takes_now(ctx, h, &copy.sel).await;
    crate::changes::tell(ctx, &h, ws, &request.changes, &edited, &commit).await;

    // What was sent stays sent: what fails from here on is part of the answer.
    let mut done = HandoffPushed {
        commit,
        committed,
        sent,
        check: None,
        pull_request: None,
        error: None,
        next: String::new(),
    };
    let check = CheckRequest {
        handoff_id: Some(h.id.clone()),
        run: Some(true),
        cause_found: request.cause_found,
        ..Default::default()
    };
    // What is blocked already is not worth the minutes of a run.
    match Box::pin(check_and(ctx, check, is_deployable)).await {
        Ok(check) => done.check = Some(check),
        Err(e) => done.error = Some(e.to_worker_error()),
    }
    let ready = done
        .check
        .as_ref()
        .filter(|c| c.ready && c.commit == done.commit)
        .filter(|_| !crate::kept::is_behind(ctx, &h.id));
    let is_ready = ready.is_some();
    // It took back all it had: there is nothing for a pull request to have.
    let nothing = nothing_new(ctx, &h, &copy, &[]).await;
    if let (Some(check), true, None) = (ready, request.pull_request, &nothing) {
        let branches = (h.branch.as_str(), env.branch.as_str());
        let over = h.fix.as_ref().and_then(|fix| fix.over.as_deref());
        let mut report = check.report.clone();
        crate::kept::merged_elsewhere(ctx, &env.id, false).await;
        let with = crate::kept::carried_pulls(ctx, &env.id, ws, &done.commit).await;
        if !with.is_empty() {
            let with: Vec<String> = with.iter().map(|n| format!("#{n}")).collect();
            report = format!("Includes {}.\n\n{report}", with.join(" and "));
        }
        let main = main_change(ctx, &h.id, check).await;
        let named = what_it_fixes(ctx, &h, &env);
        let text = says(ws, &env.branch, over, main, &report).await;
        let text = text.map(|(title, body)| (title.unwrap_or(named), body));
        match pull_request(ctx, &gh_bin, ws, repository, branches, text, &secrets).await {
            Ok((number, url, new, wrote)) => {
                if let Some(wrote) = wrote {
                    keeps_what_it_wrote(ctx, &h.id, wrote);
                }
                if new {
                    crate::taken_along::opened(ctx, &h.id, number);
                }
                let pull = FixPull {
                    number,
                    url,
                    commit: done.commit.clone(),
                };
                crate::fix::opened_pull(ctx, &h, pull.clone());
                crate::status::pull_opened(ctx, &env.id);
                done.pull_request = Some(pull);
            }
            Err(e) => done.error = Some(e.to_worker_error()),
        }
    }
    let behind = crate::kept::is_behind(ctx, &h.id);
    if is_ready && !behind && nothing.is_none() && done.error.is_none() {
        crate::stand::knows_it_is_ready(ctx, &h.id);
    }
    done.next = match behind {
        true => format!(
            "The branch is on GitHub. While this went, the fix before this one went live in {}, so this one is checked again on that: call this again with `push` of a new `iii-cloud::handoff::brief`. It brings that in by itself, with nothing for you to merge.",
            env.name
        ),
        false => nothing.unwrap_or_else(|| told_of_theirs(&h, next(&done, is_ready, &h, &env))),
    };
    if let (true, Some(chat)) = (done.next.contains(WRITES), &h.agent.session_id) {
        let heard = matches!(crate::power::elsewhere(ctx, chat).await, Ok(None));
        done.next = as_heard(done.next, heard);
    }
    Ok(done)
}

/// The fix is on GitHub: the next sending is one more.
fn went(ctx: &Ctx, id: &str) {
    ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|h| h.is(id));
        if let Some(fix) = h.and_then(|h| h.fix.as_mut()) {
            fix.sent = true;
        }
    });
}

/// Of the files that a call names, those that changed since the fix last went to GitHub. `None`: git did not
/// say in time.
pub(crate) async fn changed_since(
    ctx: &Arc<Ctx>,
    request: &HandoffPushRequest,
) -> Option<BTreeSet<String>> {
    let now = arguments(ctx, &request.handoff_id);
    let now = tokio::time::timeout(LOOKS, now).await.ok()??;
    let its: BTreeSet<String> = request
        .files
        .iter()
        .map(|f| crate::changes::named(f))
        .collect();
    Some(now.files.into_iter().filter(|f| its.contains(f)).collect())
}

/// How long the gate waits for what a call would be refused for: past it, the person is asked.
pub(crate) const LOOKS: Duration = Duration::from_secs(2);

/// Why the call would be refused with nothing sent, or its check would stop, looked at before the person is asked
/// about it: their OK is not spent on that. The call looks again when it runs. None: nothing is in its way, or
/// git, GitHub or iii cloud did not say in time.
pub(crate) async fn refusal(
    ctx: &Arc<Ctx>,
    h: &Handoff,
    copy: &Copy,
    request: &HandoffPushRequest,
) -> Option<CloudError> {
    let (ws, env) = (copy.sel.workspace.as_path(), &copy.sel.env);
    let until = tokio::time::Instant::now() + LOOKS;
    let here = async {
        as_it_says(h, &copy.repository, env, request)?;
        fix_branch(&copy.sel).await?;
        let changed = goes(ctx, copy, env, request).await?;
        let secrets = Secrets::of(&every_pair_at(ctx, &copy.sel, &copy.folder));
        let going = leak::would_go(ws, &changed, &request.message).await?;
        let compared = [env.branch.as_str(), h.branch.as_str()];
        no_secret_value(ws, &secrets, &compared, &going).await
    };
    let in_cloud = async { environment(ctx, &copy.sel).await.map(drop) };
    let there = async {
        let gh_bin = ctx.config().await.gh_bin.clone();
        let remote = remote_head(ws, &h.branch).await?;
        let lease = may_send(&gh_bin, ws, &h.branch, remote.as_deref()).await;
        lease.map(drop)
    };
    let checked = async {
        // The branch alone, as they asked: what its check says stops nothing.
        if env.production && !request.pull_request {
            return Ok(());
        }
        let stops = crate::check::stops_here(ctx, &copy.sel, until).await;
        match stops.is_empty() {
            true => Ok(()),
            false => Err(refused(would_stop(&stops))),
        }
    };
    let (in_cloud, there, here, checked) = tokio::join!(
        tokio::time::timeout_at(until, in_cloud),
        tokio::time::timeout_at(until, there),
        tokio::time::timeout_at(until, here),
        // It ends by then by itself, with what it knows.
        checked
    );
    let all = [in_cloud, there, here].into_iter().flatten();
    all.chain([checked]).filter_map(Res::err).find(is_refusal)
}

/// What the check would stop at, with the way out of each.
fn would_stop(stops: &[Problem]) -> String {
    let each = stops.iter().map(|p| {
        let said = [Some(&p.title), p.detail.as_ref(), p.fix.as_ref()];
        let said: Vec<&str> = said
            .into_iter()
            .flatten()
            .map(|s| s.trim_end_matches('.'))
            .collect();
        format!("{}.", said.join(". "))
    });
    format!(
        "its check would stop at what follows, so there is nothing for the person to approve yet.\n\n{}\n\nSettle it in the worktree, read the brief again and make this call with the `files` of its `push`.",
        each.collect::<Vec<_>>().join("\n\n")
    )
}

/// Said by this worker of the call, and not of a program that failed, which may answer the next time.
pub(crate) fn is_refusal(e: &CloudError) -> bool {
    !["GIT_FAILED", "GH_FAILED", "TOOL_MISSING"].contains(&&*e.code)
}

/// The arguments of the call for the worktree as it is now. `None` when the hand-off has nothing it
/// may send: it only reads, or it has no worktree of its own.
pub async fn arguments(ctx: &Arc<Ctx>, handoff_id: &str) -> Option<BriefPush> {
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|h| h.is(handoff_id)).cloned())?;
    let none = h.fix.as_ref().and_then(|f| f.said_no) == Some(SaidNo::PullRequest);
    if h.agent.intent != Intent::Fix {
        return None;
    }
    let h = crate::project::catches_up(ctx, h).await;
    let copy = its_copy(ctx, &h).await.ok()?;
    let h = crate::fix::takes_now(ctx, h, &copy.sel).await;
    let ws = copy.sel.workspace.as_path();
    let (changed, _) = crate::run::dirty_split(ctx, ws).await?;
    let going: BTreeSet<String> = changed.into_iter().chain(unsent(ws).await.ok()?).collect();
    Some(BriefPush {
        handoff_id: h.id,
        repository: copy.repository,
        branch: h.branch,
        files: going.into_iter().collect(),
        pull_request: copy.sel.env.production && !none,
    })
}

/// Why a sending of this fix has nothing to send, for its agent. None: it has something, or git did not
/// say. The commits of the ready fix it began over are that one's: they went with it. What a run left
/// there is the fix's when the call names it.
pub(crate) async fn nothing_new(
    ctx: &Ctx,
    h: &Handoff,
    copy: &Copy,
    named: &[String],
) -> Option<String> {
    let fix = h.fix.as_ref()?;
    let ws = copy.sel.workspace.as_path();
    let (changed, left) = crate::run::dirty_split(ctx, ws).await?;
    let its = !changed.is_empty() || left.iter().any(|file| named.contains(file));
    if its || !unsent(ws).await.ok()?.is_empty() {
        return None;
    }
    let base = format!("refs/remotes/origin/{}", copy.sel.env.branch);
    if !crate::fix::adds_nothing(ws, fix, &base, &head(ws).await.ok()?).await {
        return None;
    }
    Some(match fix.over.is_some() {
        _ if h.kind == HandoffKind::Ready => format!(
            "There is nothing new to send: {}, or the work before this one, has all that this worktree has. End your turn and tell the person so in one line.",
            copy.sel.env.branch
        ),
        true => "This worktree has nothing that the ready fix before it does not have, and that one goes live by itself. If it fixes this failure too, end your turn and tell the person so in one line. If it does not, fix the cause here first, then send it.".to_owned(),
        false => format!(
            "This worktree has nothing that {} does not have. If the cause is in the code, fix it here first, then send it. {}",
            copy.sel.env.branch,
            crate::handoff::NOT_IN_CODE
        ),
    })
}

/// All of this fix is on GitHub and checked already, with its pull request: why there is nothing left
/// for a sending to do, for its agent.
pub(crate) async fn all_there(ctx: &Ctx, h: &Handoff, copy: &Copy) -> Option<String> {
    let fix = h.fix.as_ref()?;
    // The person asked for another check, or the environment moved on under it.
    if fix.asked_again.is_some() || fix.landed.is_some() {
        return None;
    }
    let ws = copy.sel.workspace.as_path();
    let (changed, _) = crate::run::dirty_split(ctx, ws).await?;
    let head = head(ws).await.ok()?;
    let checked = ctx.store.read(|s| {
        let mut own = crate::handoff::own_checks(s, h);
        own.any(|c| c.ready && c.commit == head)
    });
    let pull = fix.pull.as_ref().filter(|p| p.commit == head);
    let opened = match (pull, copy.sel.env.production) {
        (Some(pull), _) => format!(", and its pull request is #{}", pull.number),
        (None, false) => String::new(),
        (None, true) => return None,
    };
    (changed.is_empty() && checked).then(|| {
        format!(
            "All of this fix is on GitHub and checked already{opened}. To check it again, call `iii-cloud::check` with its `handoff_id` and `run: true`."
        )
    })
}

// --- who calls, and for what ----------------------------------------------------------------

/// The chats the call says it comes from: the harness writes them on the calls it makes for one, in
/// what goes with the whole chain of calls and on the call itself. An agent writes neither.
pub(crate) fn callers() -> Vec<String> {
    let chain = iii_helpers::observability::get_all_baggage().remove("iii.session.id");
    let stamp = iii_sdk::current_invocation()
        .and_then(|call| call.metadata)
        .and_then(|m| m["__harness_session"].as_str().map(str::to_owned));
    chain.into_iter().chain(stamp).collect()
}

/// The hand-off, when the call is of its own chat and it may change something now.
pub(crate) fn own(ctx: &Ctx, handoff_id: &str, callers: &[String]) -> Res<Handoff> {
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|h| h.is(handoff_id)).cloned())
        .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    let session = h.agent.session_id.as_deref();
    if callers.is_empty() || callers.iter().any(|c| Some(c.as_str()) != session) {
        return Err(CloudError::new(
            "WRONG_CHAT",
            "Nothing was committed or sent: only the chat a fix was handed to sends it.",
        ));
    }
    if crate::fix::studying(&h) {
        let why = match crate::fix::at_risk(&h) {
            true => "the fix has a risk, and the person has not said to go on",
            false => "the first turn of a fix only reads",
        };
        return Err(CloudError::new(
            "NOT_AUTHORIZED",
            format!("Nothing was committed or sent: {why}."),
        ));
    }
    authorized(ctx, Some(&h.id))?;
    if h.agent.state == AgentPhase::Stopped || retired(ctx, &h) {
        return Err(CloudError::new(
            "HANDOFF_ENDED",
            "This hand-off has ended (the person stopped it, or it has been quiet too long). The person starts a new one on the page.",
        ));
    }
    Ok(h)
}

/// Where a fix works, and where it goes.
pub(crate) struct Copy {
    pub(crate) sel: Selected,
    /// The person's own folder.
    folder: PathBuf,
    /// `owner/name`, as the worktree's origin says it.
    repository: String,
}

/// The hand-off's own copy of the code: nothing is committed or sent from another folder.
pub(crate) async fn its_copy(ctx: &Ctx, h: &Handoff) -> Res<Copy> {
    let sel = selected_for(ctx, Some(&h.id)).await?;
    let main = crate::project::main_checkout(&sel.workspace).await?;
    let folder = match &h.fix {
        Some(fix) => PathBuf::from(&fix.project.path),
        None => main.clone(),
    };
    let ws = sel.workspace.to_string_lossy();
    if [&main, &folder]
        .iter()
        .any(|theirs| !own_worktree(&theirs.to_string_lossy(), &ws, &h.branch))
    {
        return Err(CloudError::new(
            "WRONG_WORKTREE",
            "This hand-off points at the person's own folder, and nothing is committed or sent from there. Call `iii-cloud::handoff::worktree` and work in the copy it answers.",
        ));
    }
    let repository = origin(&sel.workspace).await?;
    Ok(Copy {
        sel,
        folder,
        repository,
    })
}

/// The one repository origin reads from and sends to.
async fn origin(ws: &Path) -> Res<String> {
    let mut found = BTreeSet::new();
    for key in ["remote.origin.url", "remote.origin.pushurl"] {
        // No such setting is an exit code, not an address.
        let urls = git(ws, &["config", "--get-all", key])
            .await
            .unwrap_or_default();
        found.extend(urls.lines().map(crate::project::parse_remote));
    }
    match (found.len(), found.pop_first().flatten()) {
        (1, Some(repository)) => Ok(repository),
        _ => Err(CloudError::new(
            "NO_GITHUB_REMOTE",
            "The worktree's origin is not one GitHub repository. Nothing was committed or sent.",
        )),
    }
}

/// The environment as iii cloud has it now, when no environment of its project deploys the branch
/// of the worktree.
async fn environment(ctx: &Arc<Ctx>, sel: &Selected) -> Res<EnvironmentInfo> {
    let unread = || {
        CloudError::new(
            "CLOUD_UNREADABLE",
            "iii cloud can't be read now, so which branches it deploys is not known. Nothing was committed or sent. Try again.",
        )
    };
    let (env, project) = crate::status::refresh_environment_of_project(ctx, sel)
        .await
        .ok_or_else(unread)?;
    let now = Selected {
        env: env.clone(),
        ..sel.clone()
    };
    let branch = fix_branch(&now).await?;
    // A key reads its own environment only: the others are then as they were last read, above.
    let all = match ctx.conn().await.method {
        Some(Method::ApiKey) => vec![],
        _ => {
            let project = project.ok_or_else(unread)?;
            crate::project::read_environments(ctx, &sel.team_id, &project)
                .await
                .map_err(|_| unread())?
        }
    };
    if all.iter().any(|e| e.branch == branch) {
        return Err(refused(format!(
            "an environment deploys {branch}, and only the person's deploy pushes it."
        )));
    }
    Ok(env)
}

// --- what would go, and where ---------------------------------------------------------------

/// The call says where its fix goes.
fn as_it_says(
    h: &Handoff,
    repository: &str,
    env: &EnvironmentInfo,
    request: &HandoffPushRequest,
) -> Res<()> {
    let mut other = vec![];
    if !request.repository.eq_ignore_ascii_case(repository) {
        other.push(format!("the repository is {repository}"));
    }
    if request.branch != h.branch {
        other.push(format!("the branch is {}", h.branch));
    }
    if request.pull_request && !env.production {
        other.push(format!(
            "{} is not production, so it has no pull request",
            env.name
        ));
    }
    match other.is_empty() {
        true => Ok(()),
        false => Err(not_what_it_says(&other.join("; "))),
    }
}

/// The files the call would commit, when it names all that goes and none is there to hold secrets.
async fn goes(
    ctx: &Ctx,
    copy: &Copy,
    env: &EnvironmentInfo,
    request: &HandoffPushRequest,
) -> Res<Vec<String>> {
    let ws = copy.sel.workspace.as_path();
    let named: BTreeSet<String> = request.files.iter().cloned().collect();
    let changed = changed(ctx, copy, &named).await?;
    let going: BTreeSet<String> = changed.iter().cloned().chain(unsent(ws).await?).collect();
    as_named(ctx, ws, env, &named, &going).await?;
    no_secret_file(ws, &changed).await?;
    if !changed.is_empty() && request.message.trim().is_empty() {
        return Err(CloudError::invalid("message is empty"));
    }
    Ok(changed)
}

/// The arguments are not what the call would do.
fn not_what_it_says(what: &str) -> CloudError {
    CloudError::invalid(format!(
        "Nothing was committed or sent: {what}. `push` of `iii-cloud::handoff::brief` has the arguments as they are now."
    ))
}

fn refused(why: String) -> CloudError {
    CloudError::new(
        "PUSH_REFUSED",
        format!("Nothing was committed or sent: {why}"),
    )
}

async fn head(ws: &Path) -> Res<String> {
    let head = git(ws, &["rev-parse", "HEAD"]).await?;
    Ok(head.trim().to_string())
}

/// The branch on origin, with its commits brought here. `None`: origin has no such branch.
async fn remote_head(ws: &Path, branch: &str) -> Res<Option<String>> {
    let remote = crate::check::remote_ref(ws, branch).await?;
    if remote.is_some() {
        let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        git(ws, &["fetch", "--quiet", "origin", &spec]).await?;
    }
    Ok(remote)
}

/// What origin's branch must still be when it is sent (empty: no such branch), or a refusal when
/// that would drop somebody's commits. Only an earlier try whose pull request was merged is
/// replaced: its work is in the environment's branch.
async fn may_send(gh_bin: &str, ws: &Path, branch: &str, remote: Option<&str>) -> Res<String> {
    let Some(remote) = remote else {
        return Ok(String::new());
    };
    if crate::project::is_ancestor(ws, remote, "HEAD").await?
        || crate::project::was_merged(gh_bin, ws, branch, remote).await
    {
        return Ok(remote.to_string());
    }
    let commits = git(
        ws,
        &["log", "--format=%h %an: %s", &format!("HEAD..{remote}")],
    )
    .await?;
    let commits: Vec<String> = commits.lines().map(str::to_owned).collect();
    Err(refused(format!(
        "{branch} has commits on GitHub that are not in your worktree, and they are not overwritten: {}. If they belong with this fix, commit your files, run `git merge origin/{branch}` in the worktree and call this again. If you don't know whose they are, ask the person.",
        listed(&commits)
    )))
}

/// The agent's own changes that are not committed: what a local run left is not one.
async fn changed(ctx: &Ctx, copy: &Copy, named: &BTreeSet<String>) -> Res<Vec<String>> {
    let ws = copy.sel.workspace.as_path();
    if crate::project::merging(ws).await {
        return Err(CloudError::new(
            "MERGE_IN_PROGRESS",
            "Nothing was committed or sent: a merge is not finished in the worktree. Resolve it and commit it, then call this again.",
        ));
    }
    let (mut changed, _) = crate::run::dirty_split(ctx, ws).await.ok_or_else(|| {
        CloudError::new("GIT_FAILED", "git can't say what changed in the worktree.")
    })?;
    // While a local run goes, its files are among them: only what the agent names is its own.
    let slot = ws.to_string_lossy().into_owned();
    if ctx.runs.lock().unwrap().contains_key(&slot) {
        changed.retain(|file| named.contains(file));
    }
    if let Some(files) = copies_of_the_folders_changes(ws, &copy.folder).await {
        return Err(refused(format!(
            "the worktree holds copies of what the person has not committed in their own folder: {}. Take them out of the worktree and call this again.",
            listed(&files)
        )));
    }
    Ok(changed)
}

/// What the agent is told next, with whose the commits are when they are the person's own (D-236).
fn told_of_theirs(h: &Handoff, next: String) -> String {
    match crate::fix::takes_none(h) {
        true => next,
        false => format!(
            "{next} What goes live are the person's own commits: name them, and speak of changes of yours only if you made any."
        ),
    }
}

/// Of the files a sending names, the ones that the agent changed: what is not committed, and what its own commits
/// that GitHub does not have changed. `theirs`: the newest commits of the person's here. Whether it makes a commit
/// goes with them. `picked`: theirs too, by another identifier.
pub(crate) async fn by_the_agent(
    ctx: &Ctx,
    ws: &Path,
    theirs: &[String],
    picked: &[Picked],
    named: &BTreeSet<String>,
) -> Option<(BTreeSet<String>, bool)> {
    let (changed, left) = crate::run::dirty_split(ctx, ws).await?;
    let mut its: BTreeSet<String> = changed.into_iter().chain(left).collect();
    its.retain(|file| named.contains(file));
    let commits = !its.is_empty();
    let not = theirs.iter().map(String::as_str);
    let not: Vec<&str> = not.chain(["--remotes=origin"]).collect();
    let own = files_but_picked(ws, "HEAD", &not, picked).await.ok()?;
    its.extend(own.into_iter().filter(|file| named.contains(file)));
    Some((its, commits))
}

/// The files of the commits that `tip` has and `not` doesn't, but for the ones that are the person's by another
/// identifier.
pub(crate) async fn files_but_picked(
    ws: &Path,
    tip: &str,
    not: &[&str],
    picked: &[Picked],
) -> Res<Vec<String>> {
    let mut args = vec!["rev-list", tip, "--not"];
    args.extend(not);
    let all = git(ws, &args).await?;
    let its = all
        .lines()
        .filter(|sha| !picked.iter().any(|p| p.sha == *sha));
    let its: Vec<&str> = its.collect();
    match its.is_empty() {
        true => Ok(vec![]),
        false => files_of_commits(ws, &[&["--no-walk"], &its[..]].concat()).await,
    }
}

/// The files of the commits that are here and on no branch of origin.
async fn unsent(ws: &Path) -> Res<Vec<String>> {
    files_of_the_unsent(ws, &[]).await
}

async fn files_of_the_unsent(ws: &Path, only: &[&str]) -> Res<Vec<String>> {
    let unsent = ["HEAD", "--not", "--remotes=origin"];
    files_of_commits(ws, &[only, &unsent].concat()).await
}

/// The files of the commits that a `git log` with `which` has.
async fn files_of_commits(ws: &Path, which: &[&str]) -> Res<Vec<String>> {
    // `-c`: of a merge, only what is in neither side.
    let mut args = vec![
        "log",
        "-c",
        "-z",
        "--name-only",
        "--no-renames",
        "--format=",
    ];
    args.extend(which);
    let out = git(ws, &args).await?;
    let files: BTreeSet<String> = out
        .split('\0')
        .map(|f| f.trim_start_matches('\n'))
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(files.into_iter().collect())
}

/// The call names every file that goes. One more is fine when an earlier call sent it.
async fn as_named(
    ctx: &Ctx,
    ws: &Path,
    env: &EnvironmentInfo,
    named: &BTreeSet<String>,
    going: &BTreeSet<String>,
) -> Res<()> {
    let unnamed: Vec<String> = going.difference(named).cloned().collect();
    if !unnamed.is_empty() {
        return Err(not_what_it_says(&format!(
            "`files` leaves out {}. Name what belongs to the fix, and take the rest out of the worktree",
            listed(&unnamed)
        )));
    }
    let extra: Vec<&String> = named.difference(going).collect();
    if extra.is_empty() {
        return Ok(());
    }
    // What the fix adds to the environment's branch; from where it began, when origin has no such branch.
    let began = ctx
        .store
        .read(|s| s.worktree_base.get(&*ws.to_string_lossy()).cloned());
    let bases = [format!("origin/{}", env.branch)]
        .into_iter()
        .chain(began.map(|(_, sha)| sha));
    let mut sent = BTreeSet::new();
    for base in bases {
        let range = format!("{base}...HEAD");
        let args = ["diff", "-z", "--name-only", "--no-renames", &range];
        let files = git(ws, &args).await.unwrap_or_default();
        sent.extend(files.split('\0').map(str::to_owned));
    }
    let unchanged: Vec<String> = extra
        .into_iter()
        .filter(|file| !sent.contains(*file))
        .cloned()
        .collect();
    match unchanged.is_empty() {
        true => Ok(()),
        false => Err(not_what_it_says(&format!(
            "the fix does not change {}",
            listed(&unchanged)
        ))),
    }
}

/// No file that is new to the repository is there to hold secrets, in any commit that goes.
async fn no_secret_file(ws: &Path, changed: &[String]) -> Res<()> {
    let tracked = git(ws, &["ls-tree", "-r", "-z", "--name-only", "HEAD"]).await?;
    let tracked: BTreeSet<&str> = tracked.split('\0').collect();
    let mut closed: BTreeSet<String> = files_of_the_unsent(ws, &["--diff-filter=A"])
        .await?
        .into_iter()
        .collect();
    closed.extend(
        changed
            .iter()
            .filter(|file| !tracked.contains(file.as_str()))
            .cloned(),
    );
    closed.retain(|file| holds_secrets(Path::new(file)));
    if closed.is_empty() {
        return Ok(());
    }
    let closed: Vec<String> = closed.into_iter().collect();
    Err(refused(format!(
        "by its name, a new file may hold a secret: {}. Take it out of the worktree, and out of your commits when it is in one. If the project needs it, tell the person which file and why: they are the one who sends it.",
        listed(&closed)
    )))
}

/// No line that the fix adds has a secret in it, in any commit that goes, and no message has one.
async fn no_secret_value(
    ws: &Path,
    secrets: &Secrets,
    compared: &[&str],
    going: &[Piece],
) -> Res<()> {
    let leaks = secrets.leaks(ws, compared, going).await?;
    if leaks.is_empty() {
        return Ok(());
    }
    let redo = match leaks.iter().find_map(|leak| leak.commit.as_deref()) {
        Some(oldest) => format!(
            " A commit takes it along even when a later one took it out: `git reset --soft {oldest}^` in the worktree makes that commit and the ones after it into changes again, to commit without it."
        ),
        None => String::new(),
    };
    Err(refused(format!(
        "a secret would go to GitHub with it, in {}. Read it from a variable instead, whose value the person sets in iii cloud, take it out of there, and call this again.{redo} If one is not a secret, tell the person which and why: they are the one who sends it.",
        said(&leaks)
    )))
}

fn said(leaks: &[Leak]) -> String {
    listed(
        &leaks
            .iter()
            .map(|leak| leak.says.clone())
            .collect::<Vec<_>>(),
    )
}

// --- commit, send, pull request -------------------------------------------------------------

/// Commits these files and nothing else; none when nothing changed since the last call.
async fn commit(ws: &Path, files: &[String], message: &str) -> Res<Vec<String>> {
    if files.is_empty() {
        return Ok(vec![]);
    }
    // Only a file git does not know yet has to be added: `--only` takes the others as they are here,
    // deleted ones too. A name is a name: `*` or `:(top)` in one means nothing to git.
    let there: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|file| ws.join(file).symlink_metadata().is_ok())
        .collect();
    if !there.is_empty() {
        let add = ["--literal-pathspecs", "add", "--"];
        git(ws, &[&add[..], &there].concat()).await?;
    }
    let message = format!("--message={}", message.trim());
    let commit = [
        "--literal-pathspecs",
        "commit",
        "--quiet",
        "--only",
        &message,
        "--",
    ];
    let all: Vec<&str> = files.iter().map(String::as_str).collect();
    git(ws, &[&commit[..], &all].concat()).await?;
    Ok(files.to_vec())
}

async fn send(ws: &Path, branch: &str, commit: &str, lease: &str) -> Res<()> {
    let reference = format!("refs/heads/{branch}");
    let args = [
        "push",
        "--quiet",
        // Somebody may have sent to it since it was read: then git refuses.
        &format!("--force-with-lease={reference}:{lease}"),
        "origin",
        &format!("{commit}:{reference}"),
    ];
    let Err(error) = git(ws, &args).await else {
        return Ok(());
    };
    match crate::check::remote_ref(ws, branch).await {
        Ok(now) if now.as_deref().unwrap_or_default() != lease => Err(CloudError::new(
            "PUSH_REFUSED",
            format!(
                "{branch} moved on GitHub during the call, and it is not overwritten. Your files are committed in the worktree, and nothing was sent. Call this again with `push` of a new `iii-cloud::handoff::brief`: it says what is there now."
            ),
        )),
        _ => Err(error),
    }
}

/// The main change of a fix, in its agent's words, as a title. None: its agent said nothing of it.
async fn main_change(ctx: &Ctx, id: &str, check: &Check) -> Option<String> {
    let of_it = |s: &crate::store::State| s.handoffs.iter().find(|h| h.is(id)).cloned();
    let h = ctx.store.read(of_it)?;
    let changes = crate::fix::changes_of(ctx, &h, check, None).await?;
    let what = changes.all.into_iter().next()?.what?;
    let what = first_sentence(what.trim()).trim_end_matches('.');
    (!what.is_empty()).then(|| what.to_owned())
}

/// "Closes the bracket. Then says where the list comes from": the first of them. One too short to be a sentence is part of
/// the next.
fn first_sentence(text: &str) -> &str {
    let mut ends = text.match_indices(['.', '!', '?', ';']);
    let end = ends.find(|(at, _)| *at >= 12 && text[at + 1..].starts_with(char::is_whitespace));
    end.map_or(text, |(at, _)| &text[..at])
}

/// What this worker wrote on a pull request, of whichever fix wrote it last.
fn wrote_on(ctx: &Ctx, url: &str) -> Option<PullText> {
    ctx.store.read(|s| {
        let all = s
            .handoffs
            .iter()
            .filter_map(|h| h.fix.as_ref()?.wrote.as_ref());
        all.into_iter().find(|w| w.url == url).cloned()
    })
}

fn keeps_what_it_wrote(ctx: &Ctx, id: &str, wrote: PullText) {
    ctx.store.update(|s| {
        for h in &mut s.handoffs {
            let its = h.is(id);
            let Some(fix) = h.fix.as_mut() else { continue };
            fix.wrote.take_if(|w| w.url == wrote.url);
            if its {
                fix.wrote = Some(wrote.clone());
            }
        }
    });
}

/// The open pull request `on` says the whole fix again, once it was sent again (D-348): what goes live takes its name.
/// Only the words that this worker wrote: a title that the person changed leaves all of it as it is, and a text that
/// they changed stays. It holds nothing back: the commit is there already.
async fn says_it_again(
    ctx: &Ctx,
    gh_bin: &str,
    ws: &Path,
    repo: &str,
    on: &Value,
    text: Res<(String, String)>,
    secrets: &Secrets,
) -> Option<PullText> {
    // GitHub gives a text back with its own line ends.
    let there = |key: &str| Some(on[key].as_str()?.replace('\r', "").trim().to_owned());
    let mut wrote = wrote_on(ctx, on["url"].as_str()?)?;
    let (title, body) = text.ok()?;
    if there("title")? != wrote.title.trim() {
        return None;
    }
    let number = on["number"].as_u64()?.to_string();
    let mut args = vec!["pr", "edit", &number, "--repo", repo, "--title", &title];
    let its_text = there("body")? == wrote.body.trim();
    if its_text {
        args.extend(["--body", &body]);
    }
    if title == wrote.title && (!its_text || body == wrote.body) {
        return None;
    }
    let leaks = leaks_in(ws, &title, &body, secrets).await.ok()?;
    if !leaks.is_empty() {
        tracing::warn!(pull = %number, "the pull request keeps its words: a secret would go with the new ones");
        return None;
    }
    if let Err(e) = gh(gh_bin, ws, &args).await {
        tracing::warn!(pull = %number, error = %e, "the pull request keeps its words");
        return None;
    }
    wrote.title = title;
    if its_text {
        wrote.body = body;
    }
    Some(wrote)
}

/// The secrets in the words of a pull request. Of a commit that was sent some other way: its message is on GitHub
/// already.
async fn leaks_in(ws: &Path, title: &str, body: &str, secrets: &Secrets) -> Res<Vec<Leak>> {
    let text = Piece::new(Some("its text"), &format!("{title}\n{body}"));
    secrets.leaks(ws, &[], &[text]).await
}

/// The open pull request of the branch, which sending to it updated, or a new one (true), and what was written on it
/// now.
async fn pull_request(
    ctx: &Ctx,
    gh_bin: &str,
    ws: &Path,
    repo: &str,
    (head, base): (&str, &str),
    text: Res<(String, String)>,
    secrets: &Secrets,
) -> Res<(u64, String, bool, Option<PullText>)> {
    let args = [
        "pr",
        "list",
        "--repo",
        repo,
        "--head",
        head,
        "--base",
        base,
        "--state",
        "open",
        "--json",
        "number,url,isCrossRepository,title,body",
    ];
    let open: Vec<Value> = serde_json::from_str(&gh(gh_bin, ws, &args).await?)
        .map_err(|_| CloudError::new("GH_FAILED", "gh printed no JSON."))?;
    // A fork's branch of the same name is not this one.
    if let Some(pull) = open.iter().find(|p| p["isCrossRepository"] != true) {
        let url = pull["url"].as_str().unwrap_or_default();
        let number = pull["number"].as_u64().unwrap_or(0);
        let wrote = says_it_again(ctx, gh_bin, ws, repo, pull, text, secrets).await;
        return Ok((number, url.to_owned(), false, wrote));
    }
    let (title, body) = text?;
    let leaks = leaks_in(ws, &title, &body, secrets).await?;
    if !leaks.is_empty() {
        return Err(CloudError::new(
            "PULL_REQUEST_REFUSED",
            format!(
                "The pull request was not opened: a secret would go with it, in {}. Its text is the messages of the branch's commits, which are on GitHub already. Tell the person: that value has to be replaced, and they open the pull request.",
                said(&leaks)
            ),
        ));
    }
    let new = crate::promote::open_pull(gh_bin, ws, repo, head, base, &title, &body).await;
    let (number, url) = new?;
    let wrote = PullText {
        url: url.clone(),
        title,
        body,
    };
    Ok((number, url, true, Some(wrote)))
}

/// A pull request's title and text: the whole fix, not its last commit. `main`, its main change, is the title, else the
/// first line of its first commit. Then its commits' messages, from the first one on, without the lines that say who
/// wrote them, then the check's report. `over`: the commit it began at, whose messages are of an earlier fix, as are
/// those of what went live since. No title: it has only merges.
async fn says(
    ws: &Path,
    base: &str,
    over: Option<&str>,
    main: Option<String>,
    report: &str,
) -> Res<(Option<String>, String)> {
    let live = crate::check::in_another_commit(ws, &format!("origin/{base}"), "HEAD").await;
    let not = [
        Some(format!("origin/{base}")),
        over.map(str::to_owned),
        live,
    ];
    let not: Vec<String> = not.iter().flatten().map(|c| format!("^{c}")).collect();
    let mut args = vec![
        "log",
        "-z",
        "--reverse",
        "--no-merges",
        "--format=%B",
        "HEAD",
    ];
    args.extend(not.iter().map(String::as_str));
    let log = git(ws, &args).await?;
    let all = log.split('\0').map(|message| {
        let mine = |line: &&str| !line.to_ascii_lowercase().starts_with("co-authored-by:");
        let lines: Vec<&str> = message.trim().lines().filter(mine).collect();
        lines.join("\n").trim().to_owned()
    });
    let all: Vec<String> = all.filter(|message| !message.is_empty()).collect();
    let text = all.join("\n\n");
    let (title, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let (title, rest) = match &main {
        Some(main) if main != title.trim() => (main.as_str(), text.as_str()),
        _ => (title.trim(), rest),
    };
    let title = Some(title).filter(|t| !t.is_empty());
    let body = format!("{}\n\n{}", rest.trim(), report.trim());
    Ok((title.map(str::to_owned), body.trim().to_owned()))
}

/// The title of a pull request whose commits say nothing of their own. Its number has no "#": on
/// GitHub that is a pull request's. One that fixes no failure goes by the name its chat has.
fn what_it_fixes(ctx: &Ctx, h: &Handoff, of: &EnvironmentInfo) -> String {
    let env = &of.name;
    let number = ctx.store.read(|s| crate::fix::number_of(s, h));
    let worker = h.fix.as_ref().and_then(|fix| fix.worker.as_deref());
    match (h.kind, number, worker) {
        (HandoffKind::DeployFix, Some(n), _) => format!("Fix deployment {n} of {env}"),
        (HandoffKind::LiveFix, _, Some(worker)) => format!("Fix the errors of {worker} in {env}"),
        (HandoffKind::DeployFix | HandoffKind::LiveFix, ..) => format!("Fix {env}"),
        _ => ctx.store.read(|s| crate::fix::name(s, h, of)),
    }
}

/// What its button says: the fix of a deployment that failed or of the live app, and, with its own target, the
/// person's commits or an environment that gets ready. `None`: it has none.
fn button(h: &Handoff) -> Option<&'static str> {
    match h.kind {
        HandoffKind::DeployFix | HandoffKind::LiveFix if h.fix.is_some() => Some("Deploy the fix"),
        HandoffKind::Ready if crate::fix::with_a_target(h) => Some("Deploy"),
        _ => None,
    }
}

/// Whether one press puts it live.
pub(crate) fn by_one_press(h: &Handoff) -> bool {
    button(h).is_some()
}

/// What is left to the person once a fix is ready, for its agent to tell them: they were asked to merge the pull
/// request and then to deploy it, and one button does both (D-239, D-243). None: it has no such button.
fn one_press(h: &Handoff, env: &EnvironmentInfo) -> Option<String> {
    let button = button(h)?;
    let mut says = vec![format!(
        "one press is all that is left to them: “{button}”, in this chat, in Activity on this machine or in iii cloud"
    )];
    if env.production {
        says.push(
            "It merges the pull request and deploys it, so never ask them to merge".to_owned(),
        );
    }
    if h.kind != HandoffKind::Ready {
        says.push(WRITES.to_owned());
    }
    Some(says.join(". "))
}

/// The words are the press in the fix's own chat too, where this worker hears them before the agent does
/// (`heard::its_own_fix`)...
const WRITES: &str =
    "Writing “Deploy the fix” does the same, in this chat or in any other of theirs";
/// ...but for an agent of another program, which has no such step.
const NOT_HERE: &str = "Writing “Deploy the fix” does the same in any other conversation of theirs, and not in this one";

/// The answer, in a chat where the words are heard or not.
fn as_heard(next: String, heard: bool) -> String {
    match heard {
        true => next,
        false => next.replace(WRITES, NOT_HERE),
    }
}

/// What the agent does with the answer.
fn next(done: &HandoffPushed, ready: bool, h: &Handoff, env: &EnvironmentInfo) -> String {
    let branch = &h.branch;
    let again = "call this again with `push` of a new `iii-cloud::handoff::brief`";
    let run = done.check.as_ref().and_then(|c| c.run.as_ref());
    if let Some(pull) = &done.pull_request {
        let left = one_press(h, env);
        return format!(
            "Done: the pull request is {}. Tell the person what you changed, and that {}.",
            pull.url,
            left.as_deref()
                .unwrap_or("they merge and deploy it on the page")
        );
    }
    if done.error.is_some() {
        return format!(
            "The branch is on GitHub, and `error` says what failed after that. Settle it, then {again}."
        );
    }
    if ready {
        return match env.production {
            true => format!(
                "Done: the check is ready, and the person asked for no pull request, so open none. End your turn: tell them what you did, that it is on the branch {branch}, and that its pull request waits for them. Only when they ask for it, {again} and `pull_request: true`."
            ),
            false => {
                let left = one_press(h, env);
                let tell =
                    left.map(|left| format!(" Tell the person what you changed, and that {left}."));
                format!(
                    "Done: the check is ready. {} has no pull request: the checked commit is what gets deployed.{}",
                    env.name,
                    tell.unwrap_or_default()
                )
            }
        };
    }
    if let Some(run) = run.filter(|r| r.status == RunStatus::Running) {
        return format!(
            "The branch is on GitHub, and the run here still goes: observe `iii-cloud::on-change` with kind `run`, id {} and `terminal`, then {again}.",
            run.id
        );
    }
    format!(
        "The branch is on GitHub, and the check is not ready. Fix what `check` says is yours, tell the person what is theirs, then {again}."
    )
}

/// "a, b and 3 more", each as git has it.
fn listed(files: &[String]) -> String {
    let shown = files.iter().take(NAMED).cloned().collect::<Vec<_>>();
    match files.len().saturating_sub(NAMED) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_title_is_the_first_sentence_of_what_the_fix_does() {
        let long = "Closes the bracket that broke the build. Then says where the list comes from.";
        for (what, title) in [
            (long, "Closes the bracket that broke the build"),
            ("Reads v1.2 of the api", "Reads v1.2 of the api"),
            (
                "Ex. 3 of the list goes first",
                "Ex. 3 of the list goes first",
            ),
            ("Lê a porta de PORT; o resto fica", "Lê a porta de PORT"),
        ] {
            assert_eq!(first_sentence(what), title);
        }
    }

    fn of(kind: &str, fix: bool) -> Handoff {
        let checkout = json!({
            "branch": "main", "head": "x", "dirty": false, "changed_files": [], "ahead": 0, "behind": 0,
        });
        let project = json!({
            "path": "/x", "repository": "ada/shop", "checkout": checkout, "teams": [], "cloud_projects": [],
            "other_cloud_projects": [], "environments": [], "default_branch": "main", "environment": null,
            "importable": null, "github_access": null, "workspace": null, "fell_back_from": null,
            "cloud_project": null, "team": null,
        });
        let fix = fix.then(|| {
            json!({
                "project": project, "project_id": null, "incident_id": null, "errors_since": null,
                "worker": null, "evidence": [], "study": null, "pull": null,
            })
        });
        serde_json::from_value(json!({
            "id": "h1", "marker": "", "environment_id": "e1", "check_id": null, "kind": kind,
            "deployment_id": "d1", "asked_at_ms": 1, "branch": "iii-cloud/fix-1", "fix": fix,
            "agent": {
                "handoff_id": "h1", "session_id": "s1", "state": "working", "started_at": "x",
                "last_activity_at": null, "steps": 0, "current": null, "question": null,
            },
        }))
        .unwrap()
    }

    fn told(h: &Handoff, production: bool, pull: bool) -> String {
        let done = HandoffPushed {
            commit: "c1".into(),
            committed: vec![],
            sent: true,
            check: None,
            pull_request: pull.then(|| FixPull {
                number: 7,
                url: "https://github.com/ada/shop/pull/7".into(),
                commit: "c1".into(),
            }),
            error: None,
            next: String::new(),
        };
        let env =
            json!({ "id": "e1", "name": "staging", "production": production, "branch": "main" });
        next(&done, true, h, &serde_json::from_value(env).unwrap())
    }

    /// D-239: 13 of 13 fixes ended with "merge the pull request and deploy it from the page", and one button does both.
    #[test]
    fn a_ready_fix_leaves_the_person_one_press() {
        for kind in ["deploy_fix", "live_fix"] {
            let (live, staging) = (
                told(&of(kind, true), true, true),
                told(&of(kind, true), false, false),
            );
            for told in [&live, &staging] {
                for says in [
                    "Tell the person what you changed",
                    "one press is all that is left to them: “Deploy the fix”",
                    "in this chat, in Activity on this machine or in iii cloud",
                    "Writing “Deploy the fix” does the same, in this chat or in any other of theirs.",
                ] {
                    assert!(told.contains(says), "{kind} {says}: {told}");
                }
                assert!(!told.contains("on the page"), "{told}");
                // In Claude Code and the like nobody hears the words before the agent.
                assert_eq!(&as_heard(told.clone(), true), told);
                let elsewhere = as_heard(told.clone(), false);
                assert!(
                    elsewhere.contains("in any other conversation of theirs, and not in this one.")
                        && !elsewhere.contains("in this chat or in any other"),
                    "{elsewhere}"
                );
            }
            assert!(live.contains(
                "It merges the pull request and deploys it, so never ask them to merge."
            ));
            assert!(
                live.contains("/pull/7") && !staging.contains("merge"),
                "{staging}"
            );
        }
    }

    /// Outside production the brief sent them to deploy "on the page", against what the answer above says.
    #[test]
    fn the_brief_of_a_fix_sends_nobody_to_another_button() {
        let staging =
            json!({ "id": "e1", "name": "staging", "production": false, "branch": "main" });
        let step = |kind| {
            let mut h = of(kind, true);
            h.env = serde_json::from_value(staging.clone()).unwrap();
            crate::handoff::brief(&Default::default(), &h, &[]).next_step
        };
        for (kind, first) in [
            ("deploy_fix", "Read the failure"),
            ("live_fix", "What is live is not well"),
        ] {
            let step = step(kind);
            assert!(
                step.starts_with(first) && !step.contains("on the page"),
                "{step}"
            );
            assert!(
                step.contains("`next` of that call says what is left to the person"),
                "{step}"
            );
        }
        assert!(step("ready").contains("what is left to the person"));
    }

    /// D-243: what takes the person's commits ended with "you still have to merge and deploy on the page".
    #[test]
    fn a_work_that_is_ready_leaves_the_button_of_its_screen() {
        let live = told(&of("ready", true), true, true);
        assert!(
            live.ends_with("“Deploy”, in this chat, in Activity on this machine or in iii cloud. It merges the pull request and deploys it, so never ask them to merge."),
            "{live}"
        );
        let staging = told(&of("ready", true), false, false);
        assert!(
            staging
                .ends_with("“Deploy”, in this chat, in Activity on this machine or in iii cloud."),
            "{staging}"
        );
        for told in [live, staging] {
            assert!(
                !told.contains("on the page") && !told.contains("the fix"),
                "{told}"
            );
        }
    }

    /// With no such button, the way there is.
    #[test]
    fn what_has_no_button_is_told_the_way_there_is() {
        // Asked of a check on the page, it is deployed there.
        let mut checked = of("ready", true);
        checked.check_id = Some("c1".into());
        for h in [checked, of("auto", true), of("live_fix", false)] {
            let live = told(&h, true, true);
            assert!(
                live.contains("they merge and deploy it on the page"),
                "{live}"
            );
            assert!(!told(&h, false, false).contains("Deploy the fix"));
        }
        // The person asked for no pull request: nothing waits for the button.
        let none = told(&of("deploy_fix", true), true, false);
        assert!(none.contains("its pull request waits for them"), "{none}");
        assert!(!none.contains("Deploy the fix"), "{none}");
    }
}
