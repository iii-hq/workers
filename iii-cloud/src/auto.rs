//! `iii-cloud::auto::*`: what a hand-off's agent can do to its environment. Whether it may is `power`'s to answer,
//! and only `power`'s (a deploy without a hand-off: `allowed`'s); `iii-cloud::deploy` and `iii-cloud::values::save` stay the person's. No secret is taken or
//! answered here: `fill` makes the value itself and answers names only.

use std::sync::Arc;

use rand::RngCore;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::power::{self, Act, Action, Caller, For, Standing};
use crate::types::*;

/// The placeholder `fill` writes: plainly not a real value.
const PLACEHOLDER: &str = "iii-placeholder-not-a-real-value";

/// The environment is known not to be production (an unknown flag counts as production).
pub fn may_deploy(h: &Handoff) -> bool {
    h.env.as_ref().is_some_and(|e| !e.production)
}

/// Deploy the hand-off's newest ready check: an environment that is not production, or production when the person
/// said the agent may. Or a ready check by its id, where the person lets any agent deploy.
pub async fn deploy(ctx: &Arc<Ctx>, request: AutoDeployRequest) -> Res<Deploy> {
    let handoff_id = match (request.handoff_id, request.check_id) {
        (Some(id), None) => id,
        (None, Some(check)) => {
            let out = crate::allowed::deploy(ctx, check).await?;
            return Ok(crate::agent_log::deploy(ctx, out).await);
        }
        _ => {
            return Err(CloudError::invalid(
                "give one of them: `handoff_id` (your hand-off), or `check_id` (a ready check, where the person lets agents deploy)",
            ));
        }
    };
    let (check_id, commit) = ctx
        .store
        .read(|s| {
            let h = s.handoffs.iter().find(|h| h.is(&handoff_id))?;
            power::ready(s, h)
        })
        .unzip();
    let permit = power::may(
        ctx,
        &handoff_id,
        Action {
            act: Act::Deploy,
            target: commit.clone().unwrap_or_default(),
            why: request.why,
            expected_serving: request.expected_serving,
            commit,
            value: None,
        },
    )
    .await?;
    let out = send(ctx, &permit, check_id.unwrap_or_default()).await;
    permit.ended(out.as_ref().map(Some));
    Ok(crate::agent_log::deploy(ctx, out?).await)
}

/// Production takes the commit by a pull request, any other environment as an assisted deploy.
async fn send(ctx: &Arc<Ctx>, permit: &power::Permit, check_id: String) -> Res<Deploy> {
    let pr = match permit.production {
        true => crate::pull::number_for(ctx, permit, permit.target()).await?,
        false => None,
    };
    crate::deploy::deploy_for(
        ctx,
        DeployRequest {
            handoff_id: Some(permit.handoff.id.clone()),
            check_id,
            pr,
            deployment_id: None,
        },
        permit,
    )
    .await
}

/// Write generated values and placeholders, as secrets, for names the app reads and iii cloud
/// lacks. All refused before any is written.
pub async fn fill(ctx: &Arc<Ctx>, request: AutoFillRequest) -> Res<AutoFilled> {
    let caller = Caller::asking(ctx).await;
    // Never in production, whatever the hand-off's reach.
    let Standing { handoff: h, sel } =
        power::stands(ctx, &request.handoff_id, &caller, For::Fill).await?;
    if h.mode != Some(AutoMode::Test) {
        return Err(CloudError::new(
            "NOT_TEST_MODE",
            "Only the person's \"just test the deploy\" choice lets the worker fill names. Ask the person for the rest, with `iii-cloud::secret`.",
        ));
    }
    if request.items.is_empty() {
        return Err(CloudError::invalid("items is empty"));
    }
    let manifest = crate::values::manifest_of(ctx, &sel, None)?;
    let m = crate::local::Manifest::load(&sel.workspace, Some(&manifest)).ok_or_else(|| {
        CloudError::new(
            "NOT_READ_BY_FILE",
            format!("{manifest} can't be read, so no name can be checked against it."),
        )
    })?;
    let uses = m.reads();
    // Unreadable cloud: nothing is known to be unset, so nothing is written.
    let stored = crate::values::stored(ctx, &sel.team_id, &sel.env.id)
        .await
        .ok_or_else(unreadable)?;
    // A value the person already has here (the run's `.env`, or an env file of their folder) is theirs.
    let checkout = ctx.store.read(|s| {
        s.project
            .as_ref()
            .map(|p| std::path::PathBuf::from(&p.path))
    });
    let names: Vec<String> = request.items.iter().map(|i| i.name.clone()).collect();
    let mut local: Vec<String> = crate::local::worktree_env(&sel.workspace, &m)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    // The env files the compose file names (an uncommitted one whose example gives its names): a value the
    // person has there is theirs too.
    let declared: Vec<String> = m.env_examples().into_iter().map(|e| e.file).collect();
    local.extend(crate::values::names_in(&sel.workspace, &declared));
    if let Some(checkout) = checkout {
        local.extend(
            crate::values::fill_here(&checkout, &manifest, &sel.env, &names)
                .into_iter()
                .map(|(k, _, _)| k),
        );
        local.extend(crate::values::names_in(&checkout, &declared));
    }
    for (i, item) in request.items.iter().enumerate() {
        let name = item.name.as_str();
        let refuse = |code: &str, why: &str| {
            Err(CloudError::new(
                code,
                format!("{name}: {why} Nothing was filled."),
            ))
        };
        if request.items[..i].iter().any(|o| o.name == name) {
            return refuse("INVALID_REQUEST", "it is listed twice.");
        }
        if name.starts_with("IIICLOUD_") || name.starts_with("III_") {
            return refuse("RESERVED_NAME", "iii cloud and the engine own this name.");
        }
        if !crate::secret::valid_name(name) {
            return refuse("NOT_A_SECRET", "it is not a variable name.");
        }
        if !uses.iter().any(|u| u.name == name) {
            return refuse("NOT_READ_BY_FILE", &format!("{manifest} does not read it."));
        }
        if crate::local::database_shaped(name) {
            return refuse("DATABASE_FROM_CLOUD", "iii cloud creates the database.");
        }
        if m.binds(name) {
            return refuse("BOUND_BY_CLOUD", "iii cloud sets it at each deploy.");
        }
        if stored.get(name).is_some_and(|s| s.set) {
            return refuse(
                "ALREADY_SET",
                "it is already set: the person's value stays.",
            );
        }
        if local.iter().any(|n| n == name) {
            return refuse(
                "ALREADY_SET",
                "the person already has a value for it in a .env file here: it stays.",
            );
        }
    }
    let mut filled: Vec<AutoFillItem> = vec![];
    for item in &request.items {
        let stop = |why: String, filled: &[AutoFillItem]| {
            let done: Vec<&str> = filled.iter().map(|f| f.name.as_str()).collect();
            CloudError::new(
                "NOT_FILLED",
                format!("{why} Filled before it: {}.", done.join(", ")),
            )
        };
        let _one = crate::secret::name_lock(&sel.env.id, &item.name)
            .lock_owned()
            .await;
        // Read again right before the write: the person may have stopped or paused the hand-off,
        // made the environment production, or set the name, since the checks above.
        // ponytail: a change landing between these reads and the PUT still loses; iii cloud has no
        // conditional write, so the window is the one round trip.
        match power::stands(ctx, &request.handoff_id, &caller, For::Fill).await {
            Ok(_) => {}
            Err(e) if e.code == "PRODUCTION_IS_THE_PERSONS" => {
                return Err(stop(
                    format!(
                        "{} is production now: nothing more was filled.",
                        sel.env.name
                    ),
                    &filled,
                ));
            }
            Err(e) if e.code == "CLOUD_UNREADABLE" => return Err(unreadable()),
            Err(e) => {
                return Err(stop(
                    format!("{} Nothing more was filled.", e.message),
                    &filled,
                ));
            }
        }
        let now = crate::values::stored(ctx, &sel.team_id, &sel.env.id)
            .await
            .ok_or_else(unreadable)?;
        if now.get(&item.name).is_some_and(|s| s.set) {
            return Err(stop(
                format!(
                    "{} became set while this ran: the person's value stays.",
                    item.name
                ),
                &filled,
            ));
        }
        let value = match item.how {
            AutoHow::Generate => {
                let mut bytes = [0u8; 32];
                rand::thread_rng().fill_bytes(&mut bytes);
                hex::encode(bytes)
            }
            AutoHow::Placeholder => PLACEHOLDER.to_string(),
        };
        // Known to redaction before the write starts, like a typed value; marked before it too, so a
        // value iii cloud took is never unmarked (a reply lost after the write, a run .env that fails).
        // A mark whose name stays unset is dropped by `values()`.
        ctx.known_secrets.lock().unwrap().push(value.clone());
        ctx.store.update(|s| {
            s.auto_filled
                .entry(sel.env.id.clone())
                .or_default()
                .insert(item.name.clone(), item.how);
        });
        let written = crate::secret::write_value(
            ctx,
            &sel,
            &item.name,
            "secret",
            &value,
            Some(manifest.as_str()),
            false,
        )
        .await;
        // Fully written: iii cloud took it and, when the run needs it, so did the run's `.env`.
        if let Some(e) = written.cloud_error {
            return Err(stop(
                format!("iii cloud did not take {} ({}).", item.name, e.code),
                &filled,
            ));
        }
        if let Some(e) = written.local_error {
            filled.push(item.clone());
            return Err(stop(
                format!(
                    "{} is in iii cloud but the run's .env could not be written ({}).",
                    item.name, e.code
                ),
                &filled,
            ));
        }
        filled.push(item.clone());
    }
    crate::status::refresh_variables(ctx, &sel).await;
    Ok(AutoFilled {
        environment: sel.env.name.clone(),
        filled,
    })
}

fn unreadable() -> CloudError {
    CloudError::new(
        "CLOUD_UNREADABLE",
        "iii cloud's variables can't be read now, so nothing more was filled. Try again.",
    )
}
