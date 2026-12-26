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
use crate::device::Device;
use crate::error::{CloudError, Res};
use crate::moment::{Version, version_of};
use crate::screen::{Behind, Screen, ScreenKind, behind, is_screen, on_a_screen};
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
    /// The commit production's branch took a deploy's as: the pull request's merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
}

/// Deployments to production one hand-off makes before it asks the person.
pub const DEPLOYS_MAX: usize = 3;
/// Things one hand-off does before it asks the person. Going back is never among them.
const ACTS_MAX: usize = 40;

/// What it did since the person last said how far it goes. What was not sent did nothing.
fn counted(h: &Handoff) -> impl Iterator<Item = &Acted> {
    h.live.acts[h.live.counted_from.min(h.live.acts.len())..]
        .iter()
        .filter(|a| a.outcome != ActOutcome::NotSent)
}

/// Its deployments to production, of `DEPLOYS_MAX`.
pub(crate) fn deploys_made(h: &Handoff) -> usize {
    let is = |a: &&Acted| a.production && matches!(a.action, Act::Deploy | Act::Retry);
    counted(h).filter(is).count()
}

/// `expected_serving` when nothing serves.
pub const NOTHING: &str = "none";

// ------------------------------------------------------------------ who calls

/// What the harness writes in the metadata of a call it makes for an agent's chat. An agent cannot write it through
/// the harness; code that connects to the engine by itself can.
const SESSION_STAMP: &str = "__harness_session";
/// Beside it, whose words the turn goes by: the harness knows who typed each message.
const TURN_STAMP: &str = "__harness_turn";
const HARNESS: &str = "harness";

/// The conversation whose agent makes this call by itself, in a turn that goes by the person's words. `None`: anybody
/// else, as a turn that a worker, a schedule, a channel or another agent began, or what came through a queue, a pipe or
/// code of an agent's, where a mark is whatever its sender wrote. The control plane asks the same (`authority.rs`).
pub(crate) fn turn_of_the_person() -> Option<String> {
    let call = iii_sdk::current_invocation()?;
    if call.activation.is_some() || call.caller?.worker_name? != HARNESS {
        return None;
    }
    let marks = call.metadata?;
    let theirs = marks[TURN_STAMP] == "person";
    let session = marks[SESSION_STAMP].as_str().filter(|_| theirs)?;
    Some(session.to_owned())
}

/// The worker of the schedules.
const CRON: &str = "cron";

/// Workers that call whatever function somebody else names, in their own name: their call says nothing of who asked.
/// `*` ends a name that goes on.
const RELAYS: [&str; 12] = [
    // `engine::queue::enqueue` and what a message starts.
    "queue",
    "iii-queue",
    // Code an agent wrote. The sandbox's connects by itself, so it could write the harness's mark too.
    "sandbox-code-runner*",
    "code-runner",
    "fp",
    // It marks every call it makes for an agent: one without the mark is of nobody.
    "harness",
    // Calls from outside this engine.
    "mcp-server",
    "bridge",
    "mesh*",
    "http",
    "workflow",
    // What a schedule calls. It keeps the name that whoever made it typed, and an agent can have one made through the
    // queue: the person's name on it proves nothing.
    CRON,
];

/// Whose call is being served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// An agent, in this chat (`None`: the mark names none).
    Agent(Option<String>),
    /// A connection with a screen's name. What it is, `screen` asks the engine.
    Screen(String),
    /// A worker that calls for somebody and does not say who.
    Relay(String),
    /// The engine, for whoever made this observer.
    Observer(String),
    /// Nothing says who: a script or the CLI (`host:pid`), another worker, an engine too old to say (`None`).
    Other(Option<String>),
}

/// A name may say through what it came (`rbac-proxy:<session>:<name>`): any part of it counts.
pub(crate) fn is_relay(name: &str) -> bool {
    name.split(':').any(|part| {
        RELAYS.iter().any(|r| match r.strip_suffix('*') {
            Some(start) => part.starts_with(start),
            None => part == *r,
        })
    })
}

/// How often the engine is asked for a name it did not say yet, and how long between.
const NAME_TRIES: u32 = 4;
const NAME_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// The name a connection registered with.
pub(crate) async fn name_of(ctx: &Ctx, worker_id: &str) -> Option<String> {
    for n in 0..NAME_TRIES {
        if n > 0 {
            tokio::time::sleep(NAME_WAIT).await;
        }
        let list = ctx
            .plat
            .call("engine::workers::list", serde_json::json!({}))
            .await
            .ok()?;
        let name = list
            .get("workers")
            .and_then(Value::as_array)?
            .iter()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(worker_id))
            .and_then(|w| w.get("name").and_then(Value::as_str))
            .filter(|n| !n.is_empty());
        if let Some(name) = name {
            return Some(name.to_string());
        }
    }
    None
}

impl Caller {
    /// Whose call this is. One that was sent the moment its connection opened can get here before the engine put the
    /// name on it: a page that comes back with a press that waited, and also the queue with what it had left. The
    /// engine is asked then, and who still has no name is nobody.
    pub async fn asking(ctx: &Ctx) -> Self {
        let Some(mut call) = iii_sdk::current_invocation() else {
            return Self::Other(None);
        };
        if let Some(caller) = &mut call.caller
            && caller.worker_name.as_deref().unwrap_or_default().is_empty()
            && let Some(id) = &caller.worker_id
        {
            match name_of(ctx, id).await {
                Some(name) => caller.worker_name = Some(name),
                None => return Self::Relay("a connection with no name".into()),
            }
        }
        Self::of(call)
    }

    /// The same, as far as the call itself says it.
    pub fn now() -> Self {
        iii_sdk::current_invocation().map_or(Self::Other(None), Self::of)
    }

    fn of(call: iii_sdk::InvocationCtx) -> Self {
        let caller = call.caller.unwrap_or_default();
        let name = caller.worker_name.unwrap_or_default();
        // Its code writes what it likes in a call's metadata: no mark of its is the harness's.
        if name
            .split(':')
            .any(|p| p.starts_with("sandbox-code-runner"))
        {
            return Self::Relay(name);
        }
        if let Some(session) = call
            .metadata
            .as_ref()
            .and_then(|m| m.get(SESSION_STAMP))
            .filter(|s| !s.is_null())
        {
            return Self::Agent(session.as_str().map(str::to_owned));
        }
        if is_relay(&name) {
            return Self::Relay(name);
        }
        match call.activation {
            Some(a) if name.is_empty() || name == ENGINE => Self::Observer(a.observer_id),
            // Not by `caller.function_id`: the page's SDK lends a press the id of whatever observer of the page runs then.
            None if is_screen(&name) => Self::Screen(name),
            _ => Self::Other(Some(name).filter(|n| !n.is_empty())),
        }
    }

    /// A call from another chat than the one this hand-off was given to, or for nobody knows whom.
    pub(crate) fn is_another(&self, h: &Handoff) -> bool {
        match self {
            Self::Agent(session) => session.is_none() || *session != h.live.chat,
            Self::Relay(_) | Self::Observer(_) => true,
            Self::Screen(_) | Self::Other(_) => false,
        }
    }

    /// The agent of the hand-off's own chat, and the harness says so.
    fn is_own(&self, h: &Handoff) -> bool {
        matches!(self, Self::Agent(Some(session)) if h.live.chat.as_ref() == Some(session))
    }

    /// Who it is, for the record.
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Agent(_) => "an agent".into(),
            Self::Screen(name) | Self::Relay(name) | Self::Other(Some(name)) => {
                crate::moment::clean(name, &[], 80)
            }
            Self::Observer(_) => "an observer".into(),
            Self::Other(None) => "nobody knows".into(),
        }
    }
}

/// The name the engine calls an observer's target in.
const ENGINE: &str = "iii-engine";

/// What is the person's to do, on a screen: no agent's call, and nothing that calls for one. Every function of this
/// worker is here or in `AGENTS`: one that is in neither is refused to agents, and fails `tests/permissions.rs`. The
/// lists of `fp`, `code-runner` and both `iii-permissions.yaml` files say the same.
pub const PERSONS: [&str; 43] = [
    // An agent's work, its words and its power.
    "iii-cloud::handoff",
    "iii-cloud::handoff::reach",
    "iii-cloud::handoff::bind",
    "iii-cloud::handoff::stop",
    "iii-cloud::handoff::allows",
    "iii-cloud::handoff::check_again",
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
    "iii-cloud::project::checkout",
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
    "iii-cloud::on-federation",
    "iii-cloud::on-chat-frames",
    "iii-cloud::on-pre-generate",
    "iii-cloud::on-first-step",
    "iii-cloud::ui-content",
    "iii-cloud::native-ui",
];

/// What an agent may call. Each only reads, prepares, or asks `may` before it writes.
pub const AGENTS: [&str; 36] = [
    "iii-cloud::connect",
    "iii-cloud::status",
    "iii-cloud::project::resolve",
    "iii-cloud::project::use",
    "iii-cloud::project::status",
    "iii-cloud::machine::status",
    "iii-cloud::environments::options",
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
    "iii-cloud::handoff::changes",
    "iii-cloud::handoff::file",
    "iii-cloud::handoff::brief",
    "iii-cloud::handoff::progress",
    "iii-cloud::handoff::worktree",
    // The policy files name it nowhere, so the person's OK is asked for at each call.
    "iii-cloud::handoff::push",
    // The agent of the person's conversation, in a turn that goes by their words, and nobody else: it asks by itself.
    "iii-cloud::publish",
    // As far as the person let its hand-off go.
    "iii-cloud::auto::deploy",
    "iii-cloud::auto::fill",
    "iii-cloud::auto::rollback",
    "iii-cloud::auto::retry",
    "iii-cloud::auto::cancel",
    "iii-cloud::auto::restart",
    "iii-cloud::auto::set",
];

/// What takes power away is anybody's, always: `handoff::stop`, and `handoff::reach`, which asks for a screen itself
/// when it gives more.
const LESS: [&str; 2] = ["iii-cloud::handoff::stop", "iii-cloud::handoff::reach"];

/// The worker's own events and hooks: the engine calls them.
fn is_hook(id: &str) -> bool {
    id == "iii-cloud::ui-content"
        || id == "iii-cloud::native-ui"
        || id.starts_with("iii-cloud::on-")
}

/// Refuses what is not in `AGENTS` to an agent, and to a worker that hides who asked, whatever name it has now: the
/// permissions do the first, and somebody may have changed them. The CLI and a script of the person's go on as they
/// always did.
pub async fn persons_call(ctx: &Ctx, id: &str, caller: &Caller) -> Res<()> {
    if AGENTS.contains(&id) || LESS.contains(&id) {
        return Ok(());
    }
    let hidden = match caller {
        Caller::Agent(_) => {
            let why = match id {
                DEPLOY => format!("Only the person calls {id}. {THE_FIX_THEY_ASK_FOR}"),
                _ => format!("Only the person calls {id}: ask them to do it on the screen."),
            };
            return Err(CloudError::new("PERSON_ONLY", why));
        }
        _ if is_hook(id) => return Ok(()),
        Caller::Relay(name) => name.clone(),
        Caller::Observer(observer) => match observer_of(ctx, observer).await {
            Ok(()) => return Ok(()),
            Err(why) => why,
        },
        Caller::Other(None) => return Ok(()),
        Caller::Screen(name) | Caller::Other(Some(name)) => {
            let asked = match behind(ctx, name, None).await {
                Behind::Relay(what) => Err(what),
                // The engine not saying changes nothing here: anybody at this machine could always call these, and
                // only what is seen to be a relay is refused.
                Behind::ItsName | Behind::Unknown => Ok(()),
            };
            match asked {
                Ok(()) => return Ok(()),
                Err(why) => why,
            }
        }
    };
    let schedule =
        matches!(caller, Caller::Relay(name) if name.split(':').any(|part| part == CRON));
    let why = match schedule {
        true => SCHEDULED.to_string(),
        false => format!(
            "Only the person calls {id}, and this came through {hidden}, which does not say who asked. Do it on the screen."
        ),
    };
    Err(CloudError::new("PERSON_ONLY", why))
}

const DEPLOY: &str = "iii-cloud::deploy";
/// The control plane presses "Deploy the fix" for the agent of the person's conversation, and refuses any other.
const THE_FIX_THEY_ASK_FOR: &str = "In a conversation they opened, when they ask in their own words to put a ready fix live, press its button for them: control-plane::attention::respond with the item_id that control-plane::attention::list has for it and action_id \"deploy\". Anything else they deploy on the screen.";

/// The person reads it in the runs of a schedule of theirs.
const SCHEDULED: &str = "A schedule can't show who made it, so it can't change anything in iii cloud. Do this on the screen.";

/// Whoever made this observer is a worker of the person's: not one that makes them for others.
async fn observer_of(ctx: &Ctx, id: &str) -> Result<(), String> {
    let unknown = || "an observer nobody can read now".to_string();
    let info = ctx
        .plat
        .call("engine::observers::get", serde_json::json!({ "id": id }))
        .await
        .map_err(|_| unknown())?;
    let of = |at: &str| {
        info.pointer(at)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
    };
    let name = of("/worker/worker_name").ok_or_else(unknown)?;
    if is_relay(name) {
        return Err(format!("an observer that {name} made"));
    }
    let id = of("/worker/worker_id").ok_or_else(unknown)?;
    match behind(ctx, name, Some(id)).await {
        Behind::Relay(what) => Err(format!("an observer that {what} made")),
        // Its maker is gone, and with it what would say who that was.
        Behind::Unknown => Err(unknown()),
        Behind::ItsName => Ok(()),
    }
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

/// Who said how far a hand-off goes, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Given {
    pub at: String,
    pub reach: Reach,
    /// The name the caller connects to the engine as: `browser:…`, `ide-android-…`, `ide-apple-…` and `iii-desktop-…`
    /// are screens. Any program can give itself such a name, so it is what was said, not a proof.
    pub by: String,
    /// The kind of screen that name is of. Absent: it is no screen's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<ScreenKind>,
    /// The connection it came from opened after the hand-off began. It may well be the person's phone, or a page that
    /// was loaded again: something to know, not a fault. Absent: iii did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_connection: Option<bool>,
    /// It was said on the device the hand-off was started on. False: on another one, or by something that says nothing
    /// of its device: ask the person whether it was them. Absent: the start said nothing of its own, and
    /// `new_connection` is all there is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_device: Option<bool>,
}

impl Given {
    pub(crate) fn now(reach: Reach, caller: &Caller) -> Self {
        Self {
            at: now(),
            reach,
            by: caller.name(),
            screen: match caller {
                Caller::Screen(name) => crate::screen::kind_of(name),
                _ => None,
            },
            new_connection: None,
            known_device: None,
        }
    }
}

/// How many of them a hand-off keeps.
const GIVEN_MAX: usize = 20;

/// One more on the record. A long one loses what was said of less than production first, and never the first time
/// production was given: saying more after it pushes nobody out.
fn keep(given: &mut Vec<Given>, new: Given) {
    given.push(new);
    while given.len() > GIVEN_MAX {
        let end = given.len() - 1;
        let less = given[..end]
            .iter()
            .position(|g| g.reach != Reach::Production);
        given.remove(less.unwrap_or(1));
    }
}

/// It gives more than there was, or the same power over production once more: that is asked for on a screen.
fn gives(h: &Handoff, to: Reach) -> bool {
    let had = h.live.reach.unwrap_or(match h.kind {
        HandoffKind::Auto => Reach::Prepare,
        // Nobody let this one do anything in an environment.
        _ => Reach::Look,
    });
    to > had || to == Reach::Production
}

/// Set how far a hand-off goes. Less is anybody's to say; more comes from a screen of the person's (`screen`), and
/// production from its second call (`reach`). It holds from here on, also for an action being prepared. The hand-off as
/// it is now, and whether that changed anything.
fn set(
    ctx: &Ctx,
    id: &str,
    reach: Reach,
    caller: &Caller,
    screen: Res<Screen>,
    device: &Device,
    // The one that was looked at, for production: the power is for the chat it had then.
    looked_at: Option<&Handoff>,
) -> Res<(Handoff, bool)> {
    if reach != Reach::Production {
        ctx.confirms.forget(id);
    }
    let (h, changed) = ctx.store.update(|s| {
        let h = s
            .handoffs
            .iter_mut()
            // The whole id: eight characters of it are in every chat.
            .find(|h| h.id == id)
            .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
        has_an_environment(h)?;
        if gives(h, reach) {
            screen.clone()?;
        }
        let state = |h: &Handoff| {
            (
                h.live.reach,
                h.live.withdrawn,
                h.live.finished,
                h.agent.state,
                h.agent.intent,
                h.live.counted_from,
            )
        };
        let before = state(h);
        let over = is_over(ctx, h);
        if over && reach > Reach::Look && reach >= Reach::of(h) {
            return Err(ended());
        }
        if reach == Reach::Production {
            found_by_words(h)?;
            if looked_at.is_none_or(|was| chat_of(was) != chat_of(h)) {
                return Err(crate::screen::confirm_again());
            }
        }
        let looked = h.live.reach == Some(Reach::Look);
        h.live.reach = match reach {
            Reach::Prepare => prepares(h),
            _ => Some(reach),
        };
        h.live.reach_note = None;
        let since = screen.as_ref().ok().and_then(|s| s.since);
        let new_connection = since.map(|opened| opened > h.asked_at_ms);
        let known_device = screen.as_ref().ok().and_then(|_| device.started(h));
        let said = Given::now(reach, caller);
        keep(
            &mut h.live.given,
            Given {
                new_connection,
                known_device,
                ..said
            },
        );
        // What the person says again starts its count again. Whoever only takes away starts nothing.
        if screen.is_ok() {
            h.live.withdrawn &= over;
            h.live.counted_from = h.live.acts.len();
            if reach > Reach::Look && !over {
                again(h);
            }
        }
        // One the page named before the worker kept whose the power is.
        if h.live.chat.is_none() && h.bound_session.is_some() {
            h.live.chat.clone_from(&h.bound_session);
        }
        if reach == Reach::Look && h.agent.intent == Intent::Fix {
            h.agent.intent = Intent::Investigate;
        } else if looked && reach > Reach::Look && !crate::fix::studying(h) {
            // It only read because of its reach. One paused by a question stays paused, and one that has not said yet
            // what it found says it first.
            h.agent.intent = Intent::Fix;
        }
        let changed = before != state(h);
        Ok((h.clone(), changed))
    })?;
    Ok((h, changed))
}

/// Its agent may act on production at this moment. Paused by a question, it may again when that is over.
pub(crate) fn may_act_there(ctx: &Ctx, h: &Handoff) -> bool {
    h.live.reach == Some(Reach::Production)
        && !h.live.withdrawn
        && !h.live.finished
        && h.agent.state != AgentPhase::Done
        && !is_over(ctx, h)
}

fn has_an_environment(h: &Handoff) -> Res<()> {
    match h.kind {
        HandoffKind::Ask | HandoffKind::Import | HandoffKind::PullRequest => {
            Err(CloudError::invalid(
                "This one has nothing to do in an environment. Ask for a fix, and say how far it may go there.",
            ))
        }
        _ => Ok(()),
    }
}

fn is_over(ctx: &Ctx, h: &Handoff) -> bool {
    h.agent.state == AgentPhase::Stopped || crate::handoff::retired(ctx, h)
}

/// Its chat was found by its words alone: any agent that read the hand-off's marker can start one like it, so nobody
/// knows that it is the person's.
fn found_by_words(h: &Handoff) -> Res<()> {
    if its_own_chat(h) {
        return Ok(());
    }
    Err(cannot_act(
        "This hand-off's chat was not opened by the worker or by the page, so nobody can say it is the one you started.",
    ))
}

/// The chat that uses what this hand-off is given.
pub(crate) fn chat_of(h: &Handoff) -> Option<&String> {
    h.agent.session_id.as_ref().or(h.live.chat.as_ref())
}

/// Its chat is the one the worker started or the page named, or it has none yet. A fix with a target gets its chat from
/// the worker, always.
pub(crate) fn its_own_chat(h: &Handoff) -> bool {
    crate::fix::with_a_target(h)
        || h.agent
            .session_id
            .as_ref()
            .is_none_or(|s| [&h.live.chat, &h.bound_session].contains(&&Some(s.clone())))
}

/// What `prepare` gives. A fix with a target has no power in an environment at all, not even in one that is not
/// production: it gets a pull request ready, and the person's press takes it from there.
pub(crate) fn prepares(h: &Handoff) -> Option<Reach> {
    (!crate::fix::with_a_target(h)).then_some(Reach::Prepare)
}

/// Said to the person who would give production to a fix with a target.
const GOES_LIVE_BY_ITS_PRESS: &str = "This fix gets everything ready and then waits for you: it goes live when you press \"Deploy the fix\". Its agent never acts on production.";

/// The chat can't use the power it is given. Said before the person walks away.
pub(crate) fn cannot_act(why: &str) -> CloudError {
    CloudError::new(
        "CHAT_CANT_ACT",
        format!(
            "{why} It can prepare everything, and production stays yours. To let an agent act there, start it again from the page and keep its chat in iii's own agent."
        ),
    )
}

/// It was done, and it goes on: with what it could do, as far as its count goes.
pub(crate) fn again(h: &mut Handoff) {
    h.live.finished = false;
    if h.agent.state == AgentPhase::Done {
        h.agent.state = AgentPhase::Working;
    }
    if h.agent.session_id.is_some() {
        // Its next turn is on its way: the follower waits for it as for the worker's own "continue".
        h.continue_at_ms = Some(chrono::Utc::now().timestamp_millis());
        h.continue_refused = false;
    }
}

/// The harness this chat runs in, when it is not iii's own. A call from another one has no mark, so the worker can't
/// know which chat it is from, and gives it nothing in production. `Err`: nobody can say now.
pub(crate) async fn elsewhere(ctx: &Ctx, session: &str) -> Result<Option<String>, ()> {
    let read = ctx
        .plat
        .call("session::get", serde_json::json!({ "session_id": session }))
        .await
        .map_err(|_| ())?;
    Ok(harness_of(&read))
}

pub(crate) fn harness_of(session: &Value) -> Option<String> {
    session
        .pointer("/meta/harness")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty() && *h != "iii")
        .map(|h| crate::moment::clean(h, &[], 40))
}

pub(crate) fn runs_elsewhere(harness: &str) -> String {
    let name = match harness {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        other => other,
    };
    format!(
        "This chat runs in {name}, and a call from there does not say which chat it is from, so its agent can't act on production by itself."
    )
}

/// The hand-off, once it is known that it can have production; and what the person should know before they walk away.
async fn may_have_production(ctx: &Ctx, id: &str) -> Res<(Handoff, Option<String>)> {
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|h| h.id == id).cloned())
        .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    has_an_environment(&h)?;
    if is_over(ctx, &h) {
        return Err(ended());
    }
    if crate::fix::with_a_target(&h) {
        return Err(CloudError::new("CHAT_CANT_ACT", GOES_LIVE_BY_ITS_PRESS));
    }
    found_by_words(&h)?;
    let note = match chat_of(&h) {
        None => Some(CHAT_TO_COME.to_string()),
        Some(chat) => match elsewhere(ctx, chat).await {
            Ok(None) => None,
            Ok(Some(harness)) => return Err(cannot_act(&runs_elsewhere(&harness))),
            Err(()) => Some(CHAT_UNREAD.to_string()),
        },
    };
    Ok((h, note))
}

/// A first call for production, answered: what to send back in the second one, and the note. Nothing changes.
pub(crate) async fn to_confirm(
    ctx: &Ctx,
    id: &str,
    screen: &Screen,
) -> Res<(String, Option<String>)> {
    let (h, note) = may_have_production(ctx, id).await?;
    let word = ctx.confirms.give(&h, Reach::Production, screen);
    Ok((word, note))
}

/// `iii-cloud::handoff::reach`: the person changes how far an agent goes, and the agent hears it. Production takes two
/// calls: the first is answered with `confirm` and changes nothing, and the second brings it back.
pub async fn reach(ctx: &Arc<Ctx>, request: HandoffReachRequest) -> Res<HandoffReachResponse> {
    let caller = Caller::asking(ctx).await;
    let screen = on_a_screen(ctx, &caller).await;
    let mut note = None;
    let mut looked_at = None;
    if request.reach == Reach::Production {
        let screen = screen.clone()?;
        let Some(word) = &request.confirm else {
            let (confirm, note) = to_confirm(ctx, &request.handoff_id, &screen).await?;
            let now = ctx.store.read(|s| {
                let h = s.handoffs.iter().find(|h| h.id == request.handoff_id);
                h.and_then(|h| h.live.reach)
            });
            return Ok(HandoffReachResponse {
                handoff_id: request.handoff_id,
                reach: now.unwrap_or(Reach::Prepare),
                told: false,
                note,
                confirm: Some(confirm),
            });
        };
        let (h, said) = may_have_production(ctx, &request.handoff_id).await?;
        ctx.confirms.take(word, &h, Reach::Production, &screen)?;
        (note, looked_at) = (said, Some(h));
    }
    let (h, changed) = set(
        ctx,
        &request.handoff_id,
        request.reach,
        &caller,
        screen,
        &request.device,
        looked_at.as_ref(),
    )?;
    crate::history::tell(ctx, &h.id);
    // One that has not said yet what it found only reads as it is, and a turn of news would take the place of the one
    // that says it.
    let hears = h.agent.state != AgentPhase::Stopped && !crate::fix::studying(&h);
    let may = match (request.reach, h.live.reach) {
        (Reach::Prepare, None) => GETS_IT_READY,
        (reach, _) => words(reach),
    };
    let told = match h.agent.session_id.as_deref() {
        Some(session) if changed && hears => {
            crate::handoff::deliver(
                ctx,
                session,
                &format!(
                    "{} · news\niii-cloud news: {} Read `iii-cloud::handoff::brief {}` again.",
                    h.marker,
                    may,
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
        note,
        confirm: None,
    })
}

/// Said with a reach of production, when the chat that would use it is not there yet.
pub(crate) const CHAT_TO_COME: &str = "Its chat has not started yet. It acts on production only in iii's own agent: a chat in Claude Code, or in another agent, goes as far as preparing it, and production stays yours.";
/// And when it is there and can't be read.
pub(crate) const CHAT_UNREAD: &str = "Its chat can't be read now, so nobody can say yet that it can act on production. If it can't, the worker takes that back and says so on this hand-off.";

/// What `prepare` lets the agent of a fix with a target do, said to it.
const GETS_IT_READY: &str = "The person lets you go on with the fix: work in your copy of the code, try it here, and get the pull request ready. You deploy nothing: it goes live when they press \"Deploy the fix\".";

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

/// It was done: what it could do ended there, whatever wakes its chat later.
fn done() -> CloudError {
    CloudError::new(
        "HANDOFF_ENDED",
        "This hand-off was done, and what it could do ended with it. Nothing was sent. Say what you would do, and ask the person with `harness::ask`: they let you again on the screen.",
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

/// What a call wants of a hand-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    /// `auto::fill`: whatever the reach, not in production.
    Fill,
    /// `auto::deploy`. With `Fill`, what an automatic hand-off always had.
    Deploy,
    /// Anything else in an environment: the hand-off's own chat asks, with its whole id.
    Act,
}

impl For {
    fn of(act: Act) -> Self {
        match act {
            Act::Deploy => Self::Deploy,
            _ => Self::Act,
        }
    }
}

/// What the hand-off's own record says of this call, now. Nothing is awaited in it, so what it answers is true when
/// it answers.
fn holds(ctx: &Ctx, h: &Handoff, caller: &Caller, what: For) -> Res<()> {
    // Its own chat, whoever knows its id: another agent, or this chat's own sub-agent, has none of its power.
    if h.live.reach.is_some() && caller.is_another(h) || what == For::Act && !caller.is_own(h) {
        return Err(not_yours_of(caller));
    }
    if h.kind != HandoffKind::Auto && h.live.reach.is_none() {
        return Err(CloudError::new(
            "NOT_AUTOMATIC",
            "This hand-off is not an automatic one: the person starts that with \"Do it for me\" on the page.",
        ));
    }
    // A chat opened on the hand-off's own (a side chat) read the id there too. A call that names no chat is of a terminal,
    // which asks the person for its commands.
    let its_chat = |chat: &String| h.agent.session_id.as_ref() == Some(chat);
    if h.live.reach.is_none() && !crate::push::callers().iter().all(its_chat) {
        return Err(CloudError::new(
            "WRONG_CHAT",
            "Nothing was deployed or written: only the chat an automatic hand-off was handed to does that.",
        ));
    }
    if Reach::of(h) == Reach::Look {
        return Err(crate::handoff::not_authorized());
    }
    if h.agent.state == AgentPhase::Stopped || h.live.withdrawn || crate::handoff::retired(ctx, h) {
        return Err(ended());
    }
    if (h.live.reach.is_some() || what == For::Act) && h.agent.state == AgentPhase::Done {
        return Err(done());
    }
    Ok(())
}

fn not_yours_of(caller: &Caller) -> CloudError {
    match caller {
        Caller::Agent(_) => not_yours(),
        // An agent of another harness is told why, and what is left for it to do.
        _ => CloudError::new(
            "NOT_YOUR_HANDOFF",
            "This call does not say which chat it is from, so nobody can know that it is the agent the person gave this hand-off to. Nothing was sent. An agent in Claude Code, or in another agent than iii's own, can't do this: get everything ready, and tell the person what you would do.",
        ),
    }
}

pub(crate) fn not_yours() -> CloudError {
    CloudError::new(
        "NOT_YOUR_HANDOFF",
        "This hand-off is another chat's: only the agent the person gave it to can act with it.",
    )
}

/// Who reads what is one hand-off's: the person, on a screen of theirs (`None`), or an agent, by its chat. A call that
/// doesn't say who asked may be for any agent, and reads none.
pub(crate) async fn reader(ctx: &Ctx) -> Res<Option<String>> {
    let caller = Caller::asking(ctx).await;
    let person = match &caller {
        Caller::Agent(Some(session)) => return Ok(Some(session.clone())),
        // As production asks: a screen's name is not enough.
        Caller::Screen(_) => on_a_screen(ctx, &caller).await,
        _ => Err(not_yours()),
    };
    person.map(|_| None).map_err(|_| {
        CloudError::new(
            "NOT_YOUR_HANDOFF",
            "This call does not say which chat it is from, and it is from no screen of the person's: only the agent of a hand-off and the person read this.",
        )
    })
}

/// The hand-off, for whoever may read its copy of the code: its own agent, and the person when it is of a team of
/// theirs. An agent hears the same of one that is another's and of one that is not there: no id can be tried.
pub(crate) async fn readable(ctx: &Ctx, id: &str) -> Res<Handoff> {
    let agent = reader(ctx).await?;
    ctx.store
        .read(|s| {
            let conn = s.connection.as_ref();
            let of_theirs = |h: &Handoff| {
                conn.is_some_and(|c| {
                    let key = c.api_key.as_ref().map(|k| &k.team_id);
                    let teams = c.teams.iter().map(|t| &t.id).chain(key);
                    teams.into_iter().any(|t| *t == h.team_id)
                })
            };
            let h = s.handoffs.iter().find(|h| h.is(id))?;
            let may = match &agent {
                Some(session) => h.live.chat.as_ref() == Some(session),
                None => of_theirs(h),
            };
            may.then(|| h.clone())
        })
        .ok_or_else(|| match agent {
            Some(_) => CloudError::new(
                "NOT_YOUR_HANDOFF",
                "This is no hand-off of this chat: an agent reads only the copy of its own.",
            ),
            None => CloudError::invalid("no such hand-off"),
        })
}

/// The hand-off, and its environment as iii cloud has it at this moment.
pub(crate) struct Standing {
    pub handoff: Handoff,
    pub sel: Selected,
}

/// The hand-off may still act where its environment stands now. Read live: a flag kept when it was made may be old (the
/// person can have made the environment production since).
pub(crate) async fn stands(
    ctx: &Arc<Ctx>,
    handoff_id: &str,
    caller: &Caller,
    what: For,
) -> Res<Standing> {
    let never = what == For::Fill;
    let find = |id: &str| {
        ctx.store.read(|s| {
            s.handoffs
                .iter()
                .find(|h| h.is(id))
                // Eight characters of an id are in every chat's text: they name a hand-off, and give no power.
                .filter(|h| (h.live.reach.is_none() && what != For::Act) || h.id == id)
                .cloned()
        })
    };
    let h = find(handoff_id).ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    holds(ctx, &h, caller, what)?;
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
        if !caller.is_own(&h) {
            return Err(not_yours_of(caller));
        }
        if h.live.finished {
            return Err(done());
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
    if h.live.reach.is_some() || what == For::Act {
        holds(ctx, &h, caller, what)?;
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
    /// All that iii cloud lists of those that were live.
    pub went: Vec<Version>,
}

pub(crate) async fn serving(ctx: &Ctx, sel: &Selected) -> Res<Serving> {
    serves(ctx, &sel.team_id, &sel.env.id).await
}

pub(crate) async fn serves(ctx: &Ctx, team: &str, environment: &str) -> Res<Serving> {
    let base = format!("/teams/{team}/environments/{environment}");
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
    let went = all.iter().filter(|d| crate::moment::was_live(d));
    Ok(Serving {
        version,
        raw,
        moving,
        went: went.filter_map(version_of).collect(),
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

/// This commit is what production took of the one that check found ready: its own merge of it.
pub(crate) fn merged_from(h: &Handoff, checked: &str, commit: &str) -> bool {
    h.live.acts.iter().any(|a| {
        a.action == Act::Deploy
            && a.target == checked
            && a.merge
                .as_deref()
                .is_some_and(|m| crate::deploy::same_commit(m, commit))
    })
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
    let caller = Caller::asking(ctx).await;
    let Standing { handoff: h, sel } =
        stands(ctx, handoff_id, &caller, For::of(action.act)).await?;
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
    let commit = action.commit.clone().filter(|_| action.act == Act::Deploy);
    let taken = crate::deploy::take(ctx, &sel.env, commit)?;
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
    let count = |s: &mut crate::store::State| {
        let h = s
            .handoffs
            .iter_mut()
            .find(|x| x.id == h.id)
            .ok_or_else(ended)?;
        // Asked again after nothing was sent (checks that still run): one line on the record, not one for each look.
        if h.live.acts.len() > h.live.counted_from
            && h.live.acts.last().is_some_and(|a| {
                a.outcome == ActOutcome::NotSent
                    && (a.action, &a.target) == (action.act, &action.target)
            })
        {
            h.live.acts.pop();
        }
        let deploys = deploys_made(h);
        if production && matches!(action.act, Act::Deploy | Act::Retry) && deploys >= DEPLOYS_MAX {
            return Err(ask_the_person(format!(
                "You deployed to production {deploys} times in this hand-off."
            )));
        }
        let all = counted(h).count();
        if action.act != Act::Rollback && all >= ACTS_MAX {
            return Err(ask_the_person(format!(
                "You did {all} things in this hand-off."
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
            merge: None,
        });
        Ok(())
    };
    match production {
        // Without its record on the disk nobody could tell, after a restart, that it was sent, nor count it.
        true => ctx.store.save(count).map_err(|_| not_kept())??,
        false => ctx.store.update(count)?,
    }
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

fn not_kept() -> CloudError {
    CloudError::new(
        "NOT_KEPT",
        "The worker can't write down what it does (this machine's disk may be full), and in production it does nothing it can't write down. Nothing was sent. Tell the person.",
    )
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
        let what = For::of(self.action.act);
        // A deploy of a hand-off from before the person said how far it goes: as it always was.
        if self.handoff.live.reach.is_some() || what == For::Act {
            let now = stands(&self.ctx, &self.handoff.id, &self.caller, what).await?;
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
            holds(&self.ctx, &h, &self.caller, what)?;
            if self.production && h.live.reach != Some(Reach::Production) {
                return Err(production_is_theirs());
            }
            if self.production && h.live.finished {
                return Err(done());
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

    /// The commit its pull request became on production's branch.
    pub fn merged_as(&self, commit: &str) {
        self.ctx.store.update(|s| {
            if let Some(a) = act_mut(s, &self.act) {
                a.merge = Some(commit.to_string());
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
                if outcome == ActOutcome::NotSent {
                    // It changed nothing: there is nothing to go back from.
                    a.undo = None;
                }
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
