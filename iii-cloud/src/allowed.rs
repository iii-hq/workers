//! The person lets any agent on this machine deploy to one environment: said once, on a screen, kept until they take it
//! back, and never for production. What a hand-off lets its own agent do is `power`'s; this needs no hand-off.

use std::sync::Arc;

use crate::check::Selected;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::power::{self, Caller, Reach};
use crate::store::State;
use crate::types::*;

/// `iii-cloud::agents::allow`. Taking it back needs nothing of iii cloud: it works offline too.
pub async fn allow(ctx: &Arc<Ctx>, request: AgentsAllow) -> Res<AgentsAllowed> {
    let id = request.environment_id;
    let mut project = String::new();
    if request.deploy {
        crate::screen::on_a_screen(ctx, &Caller::asking(ctx).await).await?;
        let place = crate::place::chosen(ctx, Some(&id)).await?;
        project = place.project().unwrap_or_default().to_owned();
        let env = as_it_is(ctx, &place.sel).await?;
        if env.production {
            return Err(CloudError::new(
                "PRODUCTION_IS_THE_PERSONS",
                format!(
                    "{} is production. There you say how far an agent goes one piece of work at a time.",
                    env.name
                ),
            ));
        }
    }
    let said = |s: &mut State| match request.deploy {
        true => s.agents_deploy.insert(id.clone(), project.clone()),
        false => s.agents_deploy.remove(&id),
    };
    if ctx.store.save(|s| Ok::<_, CloudError>(said(s))).is_err() {
        // Taken back, it holds from now on all the same: only a restart would bring it back.
        if !request.deploy {
            ctx.store.update(said);
        }
        return Err(CloudError::new(
            "NOT_SAVED",
            "This wasn't saved: the worker can't write on this machine (its disk may be full). Make room and try again.",
        ));
    }
    Ok(AgentsAllowed {
        environment_id: id,
        deploy: request.deploy,
    })
}

/// The environment as iii cloud has it at this moment: the person can have made it production since it was read.
async fn as_it_is(ctx: &Arc<Ctx>, sel: &Selected) -> Res<EnvironmentInfo> {
    let read = crate::status::refresh_environment_of_project(ctx, sel).await;
    let (env, _) = read.filter(|(env, _)| env.id == sel.env.id).ok_or_else(|| {
        CloudError::new(
            "CLOUD_UNREADABLE",
            "iii cloud's environment can't be read now, so production can't be ruled out. Try again.",
        )
    })?;
    Ok(env)
}

/// The answer yes, for one deploy. While it lives nobody else acts on the environment.
pub struct Allowed {
    ctx: Arc<Ctx>,
    check: Check,
    caller: Caller,
    /// The environment as it was read.
    pub sel: Selected,
    _taken: crate::deploy::Sending,
}

impl Allowed {
    /// Right before each write, all of it again: the person can have taken it back since.
    pub async fn writing(&self) -> Res<()> {
        stands(&self.ctx, &self.check, &self.caller).await?;
        Ok(())
    }

    pub(crate) fn by(&self) -> DeployBy {
        DeployBy {
            agent: self.check.handoff_id.clone(),
        }
    }
}

/// `iii-cloud::auto::deploy {check_id}`.
pub(crate) async fn deploy(ctx: &Arc<Ctx>, check_id: String) -> Res<Deploy> {
    let allowed = may(ctx, &check_id).await?;
    let request = DeployRequest {
        handoff_id: allowed.check.handoff_id.clone(),
        check_id,
        pr: None,
        deployment_id: None,
    };
    crate::deploy::deploy_allowed(ctx, request, &allowed).await
}

/// **May whoever calls deploy this check, now?** Whoever: where the person lets agents, no call needs to say which it is.
pub async fn may(ctx: &Arc<Ctx>, check_id: &str) -> Res<Allowed> {
    let caller = Caller::asking(ctx).await;
    let check = ctx
        .store
        .read(|s| s.find_check(check_id).cloned())
        .ok_or_else(|| CloudError::invalid("no such check"))?;
    let sel = stands(ctx, &check, &caller).await?;
    if !check.ready {
        return Err(CloudError::new(
            "NOT_READY",
            "This check is not ready. Run `iii-cloud::check {run: true}` and fix what it finds first.",
        ));
    }
    let _taken = crate::deploy::take(ctx, &sel.env)?;
    if let Some(m) = &power::serving(ctx, &sel).await?.moving {
        return Err(power::on_its_way(&sel.env, m));
    }
    Ok(Allowed {
        ctx: ctx.clone(),
        check,
        caller,
        sel,
        _taken,
    })
}

/// The person lets agents deploy where this check is of, now, and it is not production.
async fn stands(ctx: &Arc<Ctx>, check: &Check, caller: &Caller) -> Res<Selected> {
    holds(ctx, check, caller)?;
    let mut sel = crate::check::selected_for(ctx, check.handoff_id.as_deref()).await?;
    if sel.env.id != check.environment_id {
        return Err(CloudError::new(
            "ENVIRONMENT_CHANGED",
            "Another environment is selected now: check again.",
        ));
    }
    sel.env = as_it_is(ctx, &sel).await?;
    if sel.env.production {
        return Err(power::production_is_theirs());
    }
    // Read again after the awaits.
    holds(ctx, check, caller)?;
    Ok(sel)
}

/// What is on this machine's record of it. What the person said to one agent goes before what they say of all of them:
/// one they stopped, or that only looks, doesn't deploy, with its own check or another. A chat is one agent: its last
/// hand-off here is what counts, so another one starts it again.
fn holds(ctx: &Ctx, check: &Check, caller: &Caller) -> Res<()> {
    ctx.store.read(|s| {
        if !s.agents_deploy.contains_key(&check.environment_id) {
            return Err(CloudError::new(
                "AGENTS_NOT_ALLOWED",
                "The person does not let agents deploy to this environment. Tell them the check is ready: they deploy it on the page, or turn on \"Agents can deploy here\" in the environment's Settings.",
            ));
        }
        let chat = match caller {
            Caller::Agent(session) => session.as_deref(),
            _ => None,
        };
        let is_chat = |of: &Option<String>| chat.is_some() && of.as_deref() == chat;
        // An environment has one hand-off at a time.
        if let Some(h) = s.handoffs.iter().find(|h| h.environment_id == check.environment_id) {
            let of_it = check.handoff_id.as_deref() == Some(h.id.as_str());
            let own = is_chat(&h.live.chat) || is_chat(&h.agent.session_id);
            if (of_it || own) && (h.agent.state == AgentPhase::Stopped || h.live.withdrawn) {
                return Err(power::ended());
            }
            // Done, its chat is free for other work. What it checked while it only looked stays so.
            let looks = of_it || (own && h.agent.state != AgentPhase::Done);
            if looks && Reach::of(h) == Reach::Look {
                return Err(crate::handoff::not_authorized());
            }
            if own {
                return Ok(());
            }
        }
        // The ones another took the place of, newest first.
        let last = s
            .past_handoffs
            .iter()
            .find(|r| r.environment_id == check.environment_id && is_chat(&r.session_id));
        match last {
            Some(r) if r.state == AgentPhase::Stopped => Err(power::ended()),
            _ => Ok(()),
        }
    })
}
