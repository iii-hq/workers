//! What a worker may still do on an order of iii cloud after it began.
//!
//! `remote::execute` judges an order when it comes. A fix goes on for minutes after that, and the
//! worker that runs it asks here, before each thing it does with no approval, whether the order is
//! one this machine took and whether the person still lets iii cloud give it work.

use iii_activity::{CallerCheck, IIICLOUD_REFERENCE};
use iii_sdk::Error;
use rusqlite::params;

use crate::config;
use crate::ctx::Ctx;
use crate::federation::{grants, shared};
use crate::types::{RemoteOrderRequest, RemoteOrderResponse};

/// `remote::order`.
pub async fn state(ctx: &Ctx, req: RemoteOrderRequest) -> Result<RemoteOrderResponse, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    let accepted = ctx
        .store
        .with_conn(|c| {
            c.prepare_cached(
                "SELECT 1 FROM remote_commands
                  WHERE kind = 'work.offer' AND target = ?1 AND status = 'completed'",
            )?
            .exists(params![req.work_id])
        })
        .map_err(|e| crate::functions::remote("database_error", e.to_string()))?;
    // The permissions it came through, as they are now: `federation::remote::offer` reads the same.
    let grants = grants(&config::current(&ctx.policy));
    let permitted = grants.accept_work_on
        && grants
            .accept_work
            .iter()
            .any(|kind| kind == "agent.session")
        && shared(&ctx.store).contains_key(&req.project_id);
    Ok(RemoteOrderResponse {
        accepted,
        permitted,
    })
}
