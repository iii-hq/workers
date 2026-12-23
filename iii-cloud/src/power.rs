//! How far an agent may go in an environment, and the one place that answers it: `may`. An agent's words decide
//! nothing here. Its power is the `reach` the person gave the hand-off, held by the hand-off's own chat, and
//! everything it rests on is read again right before each write (`Permit::writing`).

use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::check::Selected;
use crate::cloud::Req;
use crate::ctx::{Ctx, new_id, now, short};
use crate::error::{CloudError, Res};
use crate::moment::{Version, version_of};
use crate::types::*;

/// How far the person lets an agent go.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// It reads.
    Look,
    /// It works in its own copy of the code, tries it here, and deploys what is not production.
    Prepare,
    /// All of it, and production.
    Production,
}

/// What an agent can do to an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Deploy,
    Rollback,
    Retry,
    Cancel,
    Restart,
    Set,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActOutcome {
    /// Being prepared or sent now.
    Sending,
    /// iii cloud has it, and it is on its way.
    Sent,
    Done,
    Failed,
    /// Nothing was changed.
    NotSent,
    /// It was sent and the answer was lost, or the worker stopped in the middle: it may have happened.
    Unknown,
}

/// One thing an agent did, kept with its hand-off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Acted {
    pub id: String,
    pub at: String,
    pub action: Act,
    /// A deployment's id, the commit a deploy is of, a group, `engine`, or a variable's name.
    pub target: String,
    /// The agent's own sentence.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub outcome: ActOutcome,
    /// The environment was production then.
    #[serde(default)]
    pub production: bool,
    /// The deployment to go back to: what served when it was done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
    /// The deployment it made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    /// A variable's new value. Never a secret's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// A variable's value before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// What happened, when the outcome alone does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Deployments to production one hand-off makes before it asks the person.
pub const DEPLOYS_MAX: usize = 3;
/// Things one hand-off does before it asks the person. Going back is never among them.
const ACTS_MAX: usize = 40;
/// `expected_serving` when nothing serves.
pub const NOTHING: &str = "none";

// ------------------------------------------------------------------ who calls

/// What the harness writes in the metadata of a call it makes for an agent's chat. Agents cannot write it.
const SESSION_STAMP: &str = "__harness_session";

/// Whose call is being served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// An agent, in this chat (`None`: the mark names none).
    Agent(Option<String>),
    /// No mark: a screen, the CLI, another worker.
    Anybody,
}

impl Caller {
    pub fn now() -> Self {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        match metadata
            .as_ref()
            .map_or(&Value::Null, |m| &m[SESSION_STAMP])
        {
            Value::Null => Self::Anybody,
            session => Self::Agent(session.as_str().map(str::to_owned)),
        }
    }

    /// An agent's call, from another chat than the one this hand-off was given to.
    pub(crate) fn is_another(&self, h: &Handoff) -> bool {
        matches!(self, Self::Agent(session) if session.is_none() || *session != h.live.chat)
    }
}

/// What only the person does, on a screen. Every function of this worker is here or in `AGENTS`: one that is in
/// neither is refused to agents, and fails `tests/permissions.rs`. The lists of `fp`, `code-runner` and both
/// `iii-permissions.yaml` files say the same.
pub const PERSONS: [&str; 35] = [
    // An agent's work, its words and its power.
    "iii-cloud::handoff",
    "iii-cloud::handoff::reach",
    "iii-cloud::handoff::bind",
    "iii-cloud::handoff::stop",
    "iii-cloud::agent::feed",
    "iii-cloud::agent::send",
    "iii-cloud::agent::answer",
    // What changes iii cloud.
    "iii-cloud::deploy",
    "iii-cloud::promote",
    "iii-cloud::api::write",
    "iii-cloud::secret::provide",
    "iii-cloud::secret::generate",
    "iii-cloud::values::save",
    "iii-cloud::values::skip",
    "iii-cloud::problem::skip",
    "iii-cloud::config::import",
    "iii-cloud::override::choose",
    "iii-cloud::project::create",
    "iii-cloud::project::create_environment",
    // What changes this machine, or lists its folders.
    "iii-cloud::folders",
    "iii-cloud::clone",
    "iii-cloud::project::forget",
    "iii-cloud::disconnect",
    "iii-cloud::check::cancel",
    // What a screen follows, and what it puts away.
    "iii-cloud::logs::follow",
    "iii-cloud::logs::unfollow",
    "iii-cloud::stream::follow",
    "iii-cloud::stream::unfollow",
    "iii-cloud::alerts::dismiss",
    "iii-cloud::state::reset::dismiss",
    // The worker's own events and hooks.
    "iii-cloud::on-change",
    "iii-cloud::on-log",
    "iii-cloud::on-stream",
    "iii-cloud::on-config-change",
    "iii-cloud::ui-content",
];

/// What an agent may call. Each only reads, prepares, or asks `may` before it writes.
pub const AGENTS: [&str; 29] = [
    "iii-cloud::connect",
    "iii-cloud::status",
    "iii-cloud::project::resolve",
    "iii-cloud::project::use",
    "iii-cloud::api",
    "iii-cloud::check",
    "iii-cloud::check::get",
    "iii-cloud::check::read",
    "iii-cloud::secret",
    "iii-cloud::values",
    "iii-cloud::propose",
    "iii-cloud::watch",
    "iii-cloud::logs::said",
    "iii-cloud::logs::lines",
    "iii-cloud::version::changes",
    "iii-cloud::version::file",
    "iii-cloud::alerts",
    "iii-cloud::site::preview",
    "iii-cloud::handoffs",
    "iii-cloud::handoff::brief",
    "iii-cloud::handoff::progress",
    "iii-cloud::handoff::worktree",
    // As far as the person let its hand-off go.
    "iii-cloud::auto::deploy",
    "iii-cloud::auto::fill",
    "iii-cloud::auto::rollback",
    "iii-cloud::auto::retry",
    "iii-cloud::auto::cancel",
    "iii-cloud::auto::restart",
    "iii-cloud::auto::set",
];

/// Refuses an agent's call of what is not in `AGENTS`: the permissions do it first, and somebody may have changed them.
pub fn persons_call(id: &str, caller: &Caller) -> Res<()> {
    if !AGENTS.contains(&id) && matches!(caller, Caller::Agent(_)) {
        return Err(CloudError::new(
            "PERSON_ONLY",
            format!("Only the person calls {id}: ask them to do it on the screen."),
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------ the reach

impl Reach {
    /// How far this hand-off's agent goes now. Without a word from the person, what its kind always could.
    pub fn of(h: &Handoff) -> Self {
        // Paused by a question: it reads.
        if h.agent.intent != Intent::Fix {
            return Self::Look;
        }
        h.live.reach.unwrap_or(Self::Prepare)
    }
}

/// The reach a new hand-off is given, checked. A question reads whatever is asked with it, and gives its fix nothing.
pub fn asked(request: &HandoffRequest) -> Res<Option<Reach>> {
    match (request.reach, request.kind) {
        (None, HandoffKind::LiveFix) => Ok(Some(Reach::Prepare)),
        (None, _) | (_, HandoffKind::Ask) => Ok(None),
        (Some(_), HandoffKind::Import | HandoffKind::PullRequest) => Err(CloudError::invalid(
            "reach is for a fix: this hand-off has nothing to do in an environment",
        )),
        (reach, _) => Ok(reach),
    }
}

/// Set how far a hand-off goes. The person's own act: `handoff::reach`, or the same start pressed again with another
/// reach. It holds from here on, also for an action being prepared. The hand-off as it is now, and whether that changed
/// anything.
pub(crate) fn set(ctx: &Ctx, id: &str, reach: Reach) -> Res<(Handoff, bool)> {
    let (h, changed) = ctx.store.update(|s| {
        let h = s
            .handoffs
            .iter_mut()
            // The whole id: eight characters of it are in every chat.
            .find(|h| h.id == id)
            .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
        if matches!(
            h.kind,
            HandoffKind::Ask | HandoffKind::Import | HandoffKind::PullRequest
        ) {
            return Err(CloudError::invalid(
                "This one has nothing to do in an environment. Ask for a fix, and say how far it may go there.",
            ));
        }
        let state = |h: &Handoff| {
            (
                h.live.reach,
                h.live.withdrawn,
                h.agent.intent,
                h.live.counted_from,
            )
        };
        let before = state(h);
        let over =
            h.agent.state == AgentPhase::Stopped || crate::handoff::retired(ctx, h);
        if over && reach > Reach::Look && reach >= Reach::of(h) {
            return Err(ended());
        }
        let looked = h.live.reach == Some(Reach::Look);
        h.live.reach = Some(reach);
        h.live.withdrawn &= over;
        // What the person says again starts its count again.
        h.live.counted_from = h.live.acts.len();
        if reach == Reach::Look && h.agent.intent == Intent::Fix {
            h.agent.intent = Intent::Investigate;
        } else if looked && reach > Reach::Look {
            // It only read because of its reach. One paused by a question stays paused.
            h.agent.intent = Intent::Fix;
        }
        // The chat the person sees as this hand-off's is the one that gets it.
        if h.live.chat.is_none() {
            h.live.chat.clone_from(&h.agent.session_id);
        }
        let changed = before != state(h);
        Ok((h.clone(), changed))
    })?;
    Ok((h, changed))
}

/// `iii-cloud::handoff::reach`: the person changes how far an agent goes, and the agent hears it.
pub async fn reach(ctx: &Arc<Ctx>, request: HandoffReachRequest) -> Res<HandoffReachResponse> {
    let (h, changed) = set(ctx, &request.handoff_id, request.reach)?;
    crate::history::tell(ctx, &h.id);
    let told = match h.agent.session_id.as_deref() {
        Some(session) if changed && h.agent.state != AgentPhase::Stopped => {
            crate::handoff::deliver(
                ctx,
                session,
                &format!(
                    "{} · news\niii-cloud news: {} Read `iii-cloud::handoff::brief {}` again.",
                    h.marker,
                    words(request.reach),
                    &h.id[..8.min(h.id.len())]
                ),
                &format!("{}-reach-{}", h.id, new_id()),
                &h.workspace_path,
                h.agent.intent,
            )
            .await
        }
        _ => false,
    };
    Ok(HandoffReachResponse {
        handoff_id: h.id,
        reach: request.reach,
        told,
    })
}

/// What a reach lets the agent do, said to it.
pub fn words(reach: Reach) -> &'static str {
    match reach {
        Reach::Look => {
            "The person lets you read, and nothing else: change nothing, and say what you would do. If more is needed, ask them with `harness::ask`; only they can change it, on the screen."
        }
        Reach::Prepare => {
            "The person lets you work in your copy of the code, try it here, and deploy what is not production. Production is theirs: get everything ready, say what you would do there, and ask them with `harness::ask`; only they can change it, on the screen."
        }
        Reach::Production => {
            "The person lets you act on production in this hand-off, and only through `iii-cloud::auto::*`: `deploy`, `rollback`, `retry`, `cancel`, `restart` and `set`. Each takes `handoff_id`, `why` (one plain sentence the person reads later) and `expected_serving` (the id of the deployment you saw serving, or `none`). `MOVED_ON` means something else serves now: read it again before you decide. `ASK_THE_PERSON` means stop and ask them with `harness::ask`. When something you did makes it worse, go back first."
        }
    }
}

// ------------------------------------------------------------------ the decision

/// What an agent asks to do.
#[derive(Debug, Clone)]
pub struct Action {
    pub act: Act,
    pub target: String,
    pub why: Option<String>,
    pub expected_serving: Option<String>,
    /// The commit a deployment is of.
    pub commit: Option<String>,
    /// A variable's new value.
    pub value: Option<String>,
}

fn ended() -> CloudError {
    CloudError::new(
        "HANDOFF_ENDED",
        "This hand-off has ended (the person stopped it, or it has been quiet too long). The person starts a new one on the page.",
    )
}

pub(crate) fn production_is_theirs() -> CloudError {
    CloudError::new(
        "PRODUCTION_IS_THE_PERSONS",
        "The person deploys production on the page with \"Merge and deploy\"; you only deploy an environment that is not production.",
    )
}

pub(crate) fn ask_the_person(why: impl std::fmt::Display) -> CloudError {
    CloudError::new(
        "ASK_THE_PERSON",
        format!(
            "{why} Nothing was sent. Ask the person with `harness::ask`, and say what you would do."
        ),
    )
}

/// What the hand-off's own record says of this call, now. Nothing is awaited in it, so what it answers is true when
/// it answers.
fn holds(ctx: &Ctx, h: &Handoff, caller: &Caller) -> Res<()> {
    // Its own chat, whoever knows its id: another agent, or this chat's own sub-agent, has none of its power.
    if h.live.reach.is_some() && caller.is_another(h) {
        return Err(not_yours());
    }
    if h.kind != HandoffKind::Auto && h.live.reach.is_none() {
        return Err(CloudError::new(
            "NOT_AUTOMATIC",
            "This hand-off is not an automatic one: the person starts that with \"Do it for me\" on the page.",
        ));
    }
    if Reach::of(h) == Reach::Look {
        return Err(crate::handoff::not_authorized());
    }
    if h.agent.state == AgentPhase::Stopped || h.live.withdrawn || crate::handoff::retired(ctx, h) {
        return Err(ended());
    }
    Ok(())
}

pub(crate) fn not_yours() -> CloudError {
    CloudError::new(
        "NOT_YOUR_HANDOFF",
        "This hand-off is another chat's: only the agent the person gave it to can act with it.",
    )
}

/// The hand-off, and its environment as iii cloud has it at this moment.
pub(crate) struct Standing {
    pub handoff: Handoff,
    pub sel: Selected,
}

/// The hand-off may still act where its environment stands now. Read live: a flag kept when it was made may be old (the
/// person can have made the environment production since). `never`: whatever the reach, not in production.
pub(crate) async fn stands(
    ctx: &Arc<Ctx>,
    handoff_id: &str,
    caller: &Caller,
    never: bool,
) -> Res<Standing> {
    let find = |id: &str| {
        ctx.store.read(|s| {
            s.handoffs
                .iter()
                .find(|h| h.is(id))
                // Eight characters of an id are in every chat's text: they name a hand-off, and give no power.
                .filter(|h| h.live.reach.is_none() || h.id == id)
                .cloned()
        })
    };
    let h = find(handoff_id).ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    holds(ctx, &h, caller)?;
    let may_be = |h: &Handoff, production: bool| {
        !production || (!never && h.live.reach == Some(Reach::Production))
    };
    if !may_be(&h, !crate::auto::may_deploy(&h)) {
        return Err(production_is_theirs());
    }
    let mut sel = crate::check::selected_for(ctx, Some(&h.id)).await?;
    let (fresh, project) = crate::status::refresh_environment_of_project(ctx, &sel)
        .await
        .ok_or_else(|| {
            CloudError::new(
                "CLOUD_UNREADABLE",
                "iii cloud's environment can't be read now, so production can't be ruled out. Try again.",
            )
        })?;
    if h.live.reach.is_some() {
        let own = h
            .live
            .home
            .as_ref()
            .and_then(|p| p.cloud_project_id.clone());
        if fresh.id != h.environment_id || (own.is_some() && own != project) {
            return Err(CloudError::new(
                "CLOUD_UNREADABLE",
                "What iii cloud answered is not this hand-off's environment, so nothing was sent.",
            ));
        }
    }
    let production = fresh.production;
    if production && !never && h.live.reach == Some(Reach::Production) {
        // Nobody says who calls: a script, or an agent past its harness. Not for production.
        if *caller == Caller::Anybody {
            return Err(not_yours());
        }
        let session = h.live.chat.as_deref().ok_or_else(not_yours)?;
        if !crate::minichat::open_asks(ctx, session).await?.is_empty() {
            return Err(CloudError::new(
                "NOT_AUTHORIZED",
                "You asked the person something and they have not answered yet. Wait for the answer.",
            ));
        }
    }
    sel.env = fresh;
    // Read again after the awaits: one stopped, replaced, paused or lowered meanwhile has no power left.
    let h = find(&h.id)
        .filter(|h| h.agent.state != AgentPhase::Stopped)
        .ok_or_else(|| {
            CloudError::new(
                "HANDOFF_ENDED",
                "This hand-off has ended (the person stopped or replaced it). The person starts a new one on the page.",
            )
        })?;
    if h.live.reach.is_some() {
        holds(ctx, &h, caller)?;
    }
    if !may_be(&h, production) {
        return Err(production_is_theirs());
    }
    Ok(Standing { handoff: h, sel })
}

/// What the environment serves and what iii cloud is making for it, read now.
pub(crate) struct Serving {
    pub version: Option<Version>,
    /// The serving deployment as iii cloud lists it.
    pub raw: Option<Value>,
    pub moving: Option<Version>,
}

pub(crate) async fn serving(ctx: &Ctx, sel: &Selected) -> Res<Serving> {
    let base = format!("/teams/{}/environments/{}", sel.team_id, sel.env.id);
    let down = |_: CloudError| crate::home::unreadable("what it serves");
    let lost = || crate::home::unreadable("what it serves");
    let body = ctx
        .call(&Req::get(format!("{base}/deployments")))
        .await
        .map_err(down)?;
    let all = body
        .get("deployments")
        .and_then(Value::as_array)
        .ok_or_else(lost)?;
    let mut raw = all
        .iter()
        .find(|d| d.get("current").and_then(Value::as_bool) == Some(true))
        .cloned();
    if raw.is_none() {
        // Older than the page iii cloud lists, or nothing at all: the machines say which.
        let machines = ctx
            .call(&Req::get(format!("{base}/machines")))
            .await
            .map_err(down)?;
        if let Some(id) = machines
            .get("current_deployment_id")
            .and_then(Value::as_str)
            .filter(|id| crate::place::plain(id))
        {
            raw = Some(
                ctx.call(&Req::get(format!("{base}/deployments/{id}")))
                    .await
                    .map_err(down)?,
            );
        }
    }
    let version = match &raw {
        Some(d) => Some(version_of(d).ok_or_else(lost)?),
        None => None,
    };
    let moving = all
        .iter()
        .filter(|d| {
            matches!(
                d.get("status").and_then(Value::as_str),
                Some("queued" | "in_progress")
            )
        })
        .find_map(version_of);
    Ok(Serving {
        version,
        raw,
        moving,
    })
}

/// It acts on what it saw: what serves is the deployment the agent read last.
fn as_seen(env: &EnvironmentInfo, serving: &Serving, expected: Option<&str>) -> Res<()> {
    let id = serving.version.as_ref().map(|v| v.deployment_id.as_str());
    if expected == Some(id.unwrap_or(NOTHING)) {
        return Ok(());
    }
    let what = match &serving.version {
        Some(v) => format!(
            "{} serves #{} now ({}, commit {}).",
            env.name,
            v.number,
            v.deployment_id,
            short(&v.commit)
        ),
        None => format!("{} serves nothing now (`{NOTHING}`).", env.name),
    };
    Err(CloudError::new(
        "MOVED_ON",
        format!(
            "{what} {} Nothing was sent. Read it again, then decide.",
            match expected {
                Some(_) => "That is not what you expected.",
                None => "Say it in `expected_serving`, so that you act on what you saw.",
            }
        ),
    ))
}

/// The commit of the hand-off's newest check, when that check found it ready: the only one an agent deploys to
/// production, and what a failed deployment has to be of to be tried again.
pub(crate) fn ready(s: &crate::store::State, h: &Handoff) -> Option<(String, String)> {
    crate::handoff::own_checks(s, h)
        .next()
        // Its own, when the person said how far it goes: the check it was started from is not of its work.
        .filter(|c| c.ready && (h.live.reach.is_none() || c.handoff_id.as_deref() == Some(&h.id)))
        .map(|c| (c.id.clone(), c.commit.clone()))
}

pub(crate) fn not_ready() -> CloudError {
    CloudError::new(
        "NOT_READY",
        "The newest check of this hand-off is not ready. Run `iii-cloud::check {run: true}` and fix what it finds first.",
    )
}

/// A deployment is of exactly the commit that check found ready.
fn as_checked(ctx: &Ctx, h: &Handoff, action: &Action, production: bool) -> Res<()> {
    match action.act {
        Act::Deploy => {}
        // Outside production it only tries again what iii cloud already has.
        Act::Retry if production => {}
        _ => return Ok(()),
    }
    match (&action.commit, ctx.store.read(|s| ready(s, h))) {
        (Some(commit), Some((_, found))) if found == *commit => Ok(()),
        _ => Err(not_ready()),
    }
}

/// **May this agent do this, now?** The only place that answers. A permit means yes: the act is on the hand-off's
/// record, the environment is taken, and `Permit::writing` asks everything again before each write.
pub async fn may(ctx: &Arc<Ctx>, handoff_id: &str, mut action: Action) -> Res<Permit> {
    let caller = Caller::now();
    let Standing { handoff: h, sel } = stands(ctx, handoff_id, &caller, false).await?;
    let production = sel.env.production;
    let said = h.live.reach.is_some();
    let secrets = crate::handoff::env_values(ctx);
    action.why = action
        .why
        .map(|w| crate::moment::clean(&w, &secrets, 240))
        .filter(|w| !w.is_empty());
    if said && action.why.is_none() {
        return Err(CloudError::invalid(
            "why is missing: one plain sentence the person reads later",
        ));
    }
    as_checked(ctx, &h, &action, production)?;
    let taken = crate::deploy::take(ctx, &sel.env)?;
    let mut undo = None;
    if said {
        let now = serving(ctx, &sel).await?;
        if production || action.expected_serving.is_some() {
            as_seen(&sel.env, &now, action.expected_serving.as_deref())?;
        }
        if action.act != Act::Cancel
            && let Some(m) = &now.moving
        {
            return Err(CloudError::new(
                "DEPLOY_BUSY",
                format!(
                    "{} has a deployment on its way (#{}, {}). Wait for it, or cancel it.",
                    sel.env.name, m.number, m.deployment_id
                ),
            ));
        }
        // A restart and a variable change no version: there is none to go back to.
        if matches!(action.act, Act::Deploy | Act::Rollback | Act::Retry) {
            undo = now.version.map(|v| v.deployment_id);
        }
    }
    // Counted and written down in one step: two calls at once never both take the last one.
    let id = new_id();
    ctx.store.update(|s| {
        let h = s
            .handoffs
            .iter_mut()
            .find(|x| x.id == h.id)
            .ok_or_else(ended)?;
        let deploys = h.live.acts[h.live.counted_from.min(h.live.acts.len())..]
            .iter()
            .filter(|a| a.production && matches!(a.action, Act::Deploy | Act::Retry))
            .filter(|a| a.outcome != ActOutcome::NotSent)
            .count();
        if production && matches!(action.act, Act::Deploy | Act::Retry) && deploys >= DEPLOYS_MAX {
            return Err(ask_the_person(format!(
                "You deployed to production {deploys} times in this hand-off."
            )));
        }
        let since = h.live.acts.len().saturating_sub(h.live.counted_from);
        if action.act != Act::Rollback && since >= ACTS_MAX {
            return Err(ask_the_person(format!(
                "You did {since} things in this hand-off."
            )));
        }
        h.live.acts.push(Acted {
            id: id.clone(),
            at: now(),
            action: action.act,
            target: action.target.clone(),
            why: action.why.clone().unwrap_or_default(),
            outcome: ActOutcome::Sending,
            production,
            undo,
            deployment_id: None,
            value: action.value.clone(),
            was: None,
            note: None,
        });
        Ok(())
    })?;
    crate::history::tell(ctx, &h.id);
    Ok(Permit {
        ctx: ctx.clone(),
        handoff: h,
        sel,
        production,
        action,
        caller,
        act: id,
        sent: Mutex::new(Sent::Nothing),
        _taken: taken,
    })
}

/// What left this machine under a permit.
enum Sent {
    Nothing,
    /// A write was sent, and nothing says yet what became of it.
    Asked,
    /// It happened, in words.
    Landed(String),
}

/// The answer yes, for one action. While it lives nobody else acts on the environment. Dropped before `ended` (the
/// call was cut), the act is kept as what was known of it.
pub struct Permit {
    ctx: Arc<Ctx>,
    pub handoff: Handoff,
    /// The environment as it was read.
    pub sel: Selected,
    pub production: bool,
    action: Action,
    caller: Caller,
    act: String,
    sent: Mutex<Sent>,
    _taken: crate::deploy::Sending,
}

impl Permit {
    /// Right before each write: everything `may` read is read again. A stop, a lower reach, an environment that became
    /// production or a new version in between ends it here, and what it refuses was not sent.
    pub async fn writing(&self) -> Res<()> {
        // A hand-off from before the person said how far it goes: as it always was.
        if self.handoff.live.reach.is_some() {
            let now = stands(&self.ctx, &self.handoff.id, &self.caller, false).await?;
            if now.sel.env.production && !self.production {
                // It was counted, and judged, as what is not production.
                return Err(CloudError::new(
                    "MOVED_ON",
                    format!(
                        "{} became production meanwhile. Nothing more was sent. Read it again, then decide.",
                        now.sel.env.name
                    ),
                ));
            }
            as_checked(&self.ctx, &now.handoff, &self.action, self.production)?;
            if self.production || self.action.expected_serving.is_some() {
                let serving = serving(&self.ctx, &now.sel).await?;
                as_seen(
                    &now.sel.env,
                    &serving,
                    self.action.expected_serving.as_deref(),
                )?;
            }
            // Nothing is awaited between this and the write.
            let h = self
                .ctx
                .store
                .read(|s| s.handoffs.iter().find(|h| h.id == self.handoff.id).cloned())
                .ok_or_else(ended)?;
            holds(&self.ctx, &h, &self.caller)?;
            if self.production && h.live.reach != Some(Reach::Production) {
                return Err(production_is_theirs());
            }
        }
        let mut sent = self.sent.lock().unwrap();
        if matches!(*sent, Sent::Nothing) {
            *sent = Sent::Asked;
        }
        Ok(())
    }

    /// The answer says that write changed nothing.
    pub fn refused(&self) {
        let mut sent = self.sent.lock().unwrap();
        if matches!(*sent, Sent::Asked) {
            *sent = Sent::Nothing;
        }
    }

    /// Something happened, whatever comes after it.
    pub fn landed(&self, what: impl Into<String>) {
        *self.sent.lock().unwrap() = Sent::Landed(what.into());
    }

    pub fn target(&self) -> &str {
        &self.action.target
    }

    pub fn why(&self) -> &str {
        self.action
            .why
            .as_deref()
            .unwrap_or("A fix that was checked.")
    }

    /// The key its write goes with: the same act sent twice is one.
    pub fn key(&self) -> String {
        format!("iii-cloud:act:{}", self.act)
    }

    /// Something to say with an act that went well.
    pub fn note(&self, text: &str) {
        self.ctx.store.update(|s| {
            if let Some(a) = act_mut(s, &self.act) {
                a.note = Some(crate::moment::clean(text, &[], 400));
            }
        });
    }

    /// What a variable was before, once that is known.
    pub fn was(&self, value: Option<String>) {
        self.ctx.store.update(|s| {
            if let Some(a) = act_mut(s, &self.act) {
                a.was = value;
            }
        });
    }

    /// Who made what this permit makes.
    pub fn by(&self) -> DeployBy {
        DeployBy {
            agent: self.handoff.id.clone(),
        }
    }

    /// It is over: kept as it is, and told. `made`: the deployment it made.
    pub fn ended(self, out: Result<Option<&Deploy>, &CloudError>) -> Option<Acted> {
        let (outcome, note) = match out {
            Ok(Some(d)) => (outcome_of(d), None),
            Ok(None) => (ActOutcome::Done, None),
            Err(e) => self.stopped_at(Some(e)),
        };
        let made = out.ok().flatten().map(|d| d.id.clone());
        self.keep(outcome, note, made);
        // One that was live before its act knew its name.
        if let Ok(Some(d)) = out {
            crate::verify::landed(&self.ctx, d);
        }
        self.ctx.store.update(|s| act_mut(s, &self.act).cloned())
    }

    /// What a failure leaves: nothing, something, or nobody knows.
    fn stopped_at(&self, e: Option<&CloudError>) -> (ActOutcome, Option<String>) {
        let why = e.map(|e| e.message.clone());
        match &*self.sent.lock().unwrap() {
            Sent::Nothing => (ActOutcome::NotSent, why),
            Sent::Asked => (
                ActOutcome::Unknown,
                why.or_else(|| Some("Nobody waited for the answer.".into())),
            ),
            Sent::Landed(what) => (
                ActOutcome::Sent,
                Some(match why {
                    Some(why) => format!("{what} Then: {why}"),
                    None => what.clone(),
                }),
            ),
        }
    }

    fn keep(&self, outcome: ActOutcome, note: Option<String>, made: Option<String>) {
        let secrets = crate::handoff::env_values(&self.ctx);
        self.ctx.store.update(|s| {
            if let Some(a) = act_mut(s, &self.act)
                && a.outcome == ActOutcome::Sending
            {
                a.outcome = outcome;
                a.deployment_id = made;
                if let Some(n) = note {
                    a.note = Some(crate::moment::clean(&n, &secrets, 400));
                }
            }
        });
        crate::history::tell(&self.ctx, &self.handoff.id);
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let open = self.ctx.store.read(|s| {
            s.handoffs
                .iter()
                .flat_map(|h| &h.live.acts)
                .any(|a| a.id == self.act && a.outcome == ActOutcome::Sending)
        });
        if open {
            let (outcome, note) = self.stopped_at(None);
            self.keep(outcome, note, None);
        }
    }
}

fn act_mut<'a>(s: &'a mut crate::store::State, id: &str) -> Option<&'a mut Acted> {
    s.handoffs
        .iter_mut()
        .flat_map(|h| h.live.acts.iter_mut())
        .chain(s.past_handoffs.iter_mut().flat_map(|h| h.acts.iter_mut()))
        .find(|a| a.id == id)
}

fn outcome_of(d: &Deploy) -> ActOutcome {
    match d.outcome {
        Outcome::Running => ActOutcome::Sent,
        Outcome::Ready => ActOutcome::Done,
        // Another took its place: it served, or was never needed.
        Outcome::Replaced => ActOutcome::Done,
        _ => ActOutcome::Failed,
    }
}

/// A deployment moved on: the act that made it says so.
pub fn deployment_moved(ctx: &Ctx, d: &Deploy) {
    let of = |a: &Acted| {
        a.deployment_id.as_deref() == Some(d.id.as_str())
            && a.outcome == ActOutcome::Sent
            && outcome_of(d) != ActOutcome::Sent
    };
    if !ctx.store.read(|s| {
        s.handoffs
            .iter()
            .flat_map(|h| &h.live.acts)
            .chain(s.past_handoffs.iter().flat_map(|h| &h.acts))
            .any(of)
    }) {
        return;
    }
    let handoff = ctx.store.update(|s| {
        let id = s
            .handoffs
            .iter()
            .find(|h| h.live.acts.iter().any(of))
            .map(|h| h.id.clone());
        let acts = s
            .handoffs
            .iter_mut()
            .flat_map(|h| h.live.acts.iter_mut())
            .chain(s.past_handoffs.iter_mut().flat_map(|h| h.acts.iter_mut()));
        for a in acts.filter(|a| of(a)) {
            a.outcome = outcome_of(d);
            a.note = d.failure.as_ref().map(|f| f.title.clone());
        }
        id
    });
    if let Some(id) = handoff {
        crate::history::tell(ctx, &id);
    }
}

/// After a restart: what was being sent when the worker stopped is said as it is. It still counts.
pub fn recover(ctx: &Ctx) {
    ctx.store.update(|s| {
        for a in s
            .handoffs
            .iter_mut()
            .flat_map(|h| h.live.acts.iter_mut())
            .chain(s.past_handoffs.iter_mut().flat_map(|h| h.acts.iter_mut()))
            .filter(|a| a.outcome == ActOutcome::Sending)
        {
            a.outcome = ActOutcome::Unknown;
            a.note = Some(
                "The worker stopped while this was being sent. See what the environment serves."
                    .into(),
            );
        }
    });
}
