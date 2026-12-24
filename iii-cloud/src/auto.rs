//! `iii-cloud::auto::deploy` and `iii-cloud::auto::fill`: the two powers an automatic hand-off's
//! agent has. Each checks everything itself from the hand-off id, and refuses a call that says it
//! comes of another chat: one opened on the hand-off's (a side chat) read the id there too. A call
//! that names no chat is of a terminal, which asks the person for its commands.
//! `iii-cloud::deploy` and `iii-cloud::values::save` stay the person's. No value is taken or
//! answered here: `fill` makes the value itself and answers names only.

use std::sync::Arc;

use rand::RngCore;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::types::*;

/// The placeholder `fill` writes: plainly not a real value.
const PLACEHOLDER: &str = "iii-placeholder-not-a-real-value";

/// The environment is known not to be production (an unknown flag counts as production).
pub fn may_deploy(h: &Handoff) -> bool {
    h.env.as_ref().is_some_and(|e| !e.production)
}

/// The hand-off's own, still going, and its environment read live from iii cloud: a flag stored
/// when the hand-off was made may be old (the person can have made the environment production
/// since). Unreadable counts as refused. Answers the hand-off with its environment and the
/// selection for it, both fresh.
async fn own(ctx: &Arc<Ctx>, handoff_id: &str) -> Res<(Handoff, crate::check::Selected)> {
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|h| h.is(handoff_id)).cloned())
        .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    if h.kind != HandoffKind::Auto {
        return Err(CloudError::new(
            "NOT_AUTOMATIC",
            "This hand-off is not an automatic one: the person starts that with \"Do it for me\" on the page.",
        ));
    }
    let its_chat = |chat: &String| h.agent.session_id.as_ref() == Some(chat);
    if !crate::push::callers().iter().all(its_chat) {
        return Err(CloudError::new(
            "WRONG_CHAT",
            "Nothing was deployed or written: only the chat an automatic hand-off was handed to does that.",
        ));
    }
    // The person paused it with a question: its powers wait until they say to go on.
    crate::handoff::authorized(ctx, Some(&h.id))?;
    // Stopped by the person, or quiet for 30 minutes after it ended: its powers end with it.
    if h.agent.state == AgentPhase::Stopped || crate::handoff::retired(ctx, &h) {
        return Err(CloudError::new(
            "HANDOFF_ENDED",
            "This hand-off has ended (the person stopped it, or it has been quiet too long). The person starts a new one on the page.",
        ));
    }
    let production = || {
        CloudError::new(
            "PRODUCTION_IS_THE_PERSONS",
            "The person deploys production on the page with \"Merge and deploy\"; you only deploy an environment that is not production.",
        )
    };
    if !may_deploy(&h) {
        return Err(production());
    }
    let mut sel = crate::check::selected_for(ctx, Some(&h.id)).await?;
    let fresh = crate::status::refresh_environment(ctx, &sel)
        .await
        .ok_or_else(|| {
            CloudError::new(
                "CLOUD_UNREADABLE",
                "iii cloud's environment can't be read now, so production can't be ruled out. Try again.",
            )
        })?;
    if fresh.production {
        return Err(production());
    }
    sel.env = fresh;
    // Read again after the awaits: one stopped or replaced meanwhile has no powers left.
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|x| x.id == h.id).cloned())
        .filter(|x| x.agent.state != AgentPhase::Stopped)
        .ok_or_else(|| {
            CloudError::new(
                "HANDOFF_ENDED",
                "This hand-off has ended (the person stopped or replaced it). The person starts a new one on the page.",
            )
        })?;
    Ok((h, sel))
}

/// Deploy the hand-off's newest ready check to its non-production environment.
pub async fn deploy(ctx: &Arc<Ctx>, request: AutoDeployRequest) -> Res<Deploy> {
    let (h, _) = own(ctx, &request.handoff_id).await?;
    let ready = ctx.store.read(|s| {
        crate::handoff::own_checks(s, &h)
            .next()
            .filter(|c| c.ready)
            .map(|c| c.id.clone())
    });
    let check_id = ready.ok_or_else(|| {
        CloudError::new(
            "NOT_READY",
            "The newest check of this hand-off is not ready. Run `iii-cloud::check {run: true}` and fix what it finds first.",
        )
    })?;
    crate::deploy::deploy(
        ctx,
        DeployRequest {
            handoff_id: Some(h.id),
            check_id,
            pr: None,
            deployment_id: None,
        },
    )
    .await
}

/// Write generated values and placeholders, as secrets, for names the app reads and iii cloud
/// lacks. All refused before any is written.
pub async fn fill(ctx: &Arc<Ctx>, request: AutoFillRequest) -> Res<AutoFilled> {
    let (h, sel) = own(ctx, &request.handoff_id).await?;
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
        match own(ctx, &request.handoff_id).await {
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
