//! `iii-cloud::auto::deploy` and `iii-cloud::auto::fill`: the two powers an automatic hand-off's
//! agent has. The worker cannot tell callers apart, so each checks everything itself from the
//! hand-off id, and `iii-cloud::deploy` and `iii-cloud::values::save` stay the person's. No value
//! is taken or answered here: `fill` makes the value itself and answers names only.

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

fn own(ctx: &Ctx, handoff_id: &str) -> Res<Handoff> {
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
    if !may_deploy(&h) {
        return Err(CloudError::new(
            "PRODUCTION_IS_THE_PERSONS",
            "The person deploys production on the page with \"Merge and deploy\"; you only deploy an environment that is not production.",
        ));
    }
    Ok(h)
}

/// Deploy the hand-off's newest ready check to its non-production environment.
pub async fn deploy(ctx: &Arc<Ctx>, request: AutoDeployRequest) -> Res<Deploy> {
    let h = own(ctx, &request.handoff_id)?;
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
    let h = own(ctx, &request.handoff_id)?;
    if h.mode != Some(AutoMode::Test) {
        return Err(CloudError::new(
            "NOT_TEST_MODE",
            "Only the person's \"just test the deploy\" choice lets the worker fill names. Ask the person for the rest, with `iii-cloud::secret`.",
        ));
    }
    if request.items.is_empty() {
        return Err(CloudError::invalid("items is empty"));
    }
    let sel = crate::check::selected_for(ctx, Some(&h.id)).await?;
    let manifest = crate::values::manifest_of(ctx, &sel, None)?;
    let m = crate::local::Manifest::load(&sel.workspace, Some(&manifest)).ok_or_else(|| {
        CloudError::new(
            "NOT_READ_BY_FILE",
            format!("{manifest} can't be read, so no name can be checked against it."),
        )
    })?;
    let uses = m.variable_uses().0;
    // Unreadable cloud: nothing is known to be unset, so nothing is written.
    let stored = crate::values::stored(ctx, &sel.team_id, &sel.env.id)
        .await
        .ok_or_else(|| {
            CloudError::new(
                "CLOUD_UNREADABLE",
                "iii cloud's variables can't be read now, so nothing was filled. Try again.",
            )
        })?;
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
    }
    let mut filled: Vec<AutoFillItem> = vec![];
    for item in &request.items {
        let value = match item.how {
            AutoHow::Generate => {
                let mut bytes = [0u8; 32];
                rand::thread_rng().fill_bytes(&mut bytes);
                hex::encode(bytes)
            }
            AutoHow::Placeholder => PLACEHOLDER.to_string(),
        };
        // Known to redaction before the write starts, like a typed value.
        ctx.known_secrets.lock().unwrap().push(value.clone());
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
        if let Some(e) = written.cloud_error {
            let done: Vec<&str> = filled.iter().map(|f| f.name.as_str()).collect();
            return Err(CloudError::new(
                &e.code,
                format!(
                    "iii cloud did not take {}. Filled before it: {}.",
                    item.name,
                    done.join(", ")
                ),
            ));
        }
        ctx.store.update(|s| {
            s.auto_filled
                .entry(sel.env.id.clone())
                .or_default()
                .insert(item.name.clone(), item.how);
        });
        filled.push(item.clone());
    }
    crate::status::refresh_variables(ctx, &sel).await;
    Ok(AutoFilled {
        environment: sel.env.name.clone(),
        filled,
    })
}
