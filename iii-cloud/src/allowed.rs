//! The person lets any agent on this machine deploy to one environment: said once, on a screen, kept until they take it
//! back, and never for production. What a hand-off lets its own agent do is `power`'s; this needs no hand-off.

use std::sync::Arc;

use crate::check::Selected;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::power::{self, Caller, Reach};
use crate::types::*;

/// `iii-cloud::agents::allow`. Taking it back needs nothing of iii cloud: it works offline too.
pub async fn allow(ctx: &Arc<Ctx>, request: AgentsAllow) -> Res<AgentsAllowed> {
    let id = request.environment_id;
    if request.deploy {
        crate::screen::on_a_screen(ctx, &Caller::asking(ctx).await).await?;
        let sel = crate::place::chosen(ctx, Some(&id)).await?.sel;
        let env = as_it_is(ctx, &sel).await?;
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
    ctx.store.update(|s| match request.deploy {
        true => s.agents_deploy.insert(id.clone()),
        false => s.agents_deploy.remove(&id),
    });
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
/// one they stopped, or that only looks, doesn't deploy.
fn holds(ctx: &Ctx, check: &Check, caller: &Caller) -> Res<()> {
    ctx.store.read(|s| {
        if !s.agents_deploy.contains(&check.environment_id) {
            return Err(CloudError::new(
                "AGENTS_NOT_ALLOWED",
                "The person does not let agents deploy to this environment. Nothing was sent. Tell them it is ready: they deploy it on the page, or turn on \"Agents can deploy here\" in the environment's Settings.",
            ));
        }
        for h in s.handoffs.iter().filter(|h| h.environment_id == check.environment_id) {
            let of_it = check.handoff_id.as_deref() == Some(h.id.as_str());
            let stopped = h.agent.state == AgentPhase::Stopped || h.live.withdrawn;
            if of_it && stopped {
                return Err(power::ended());
            }
            let at_work = !stopped && h.agent.state != AgentPhase::Done;
            if at_work && (of_it || caller.is_own(h)) && Reach::of(h) == Reach::Look {
                return Err(crate::handoff::not_authorized());
            }
        }
        Ok(())
    })
}
