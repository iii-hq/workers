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
use crate::federation::{Control, grants, shared};
use crate::types::{RemoteOrderRequest, RemoteOrderResponse};

/// What the order of a press of "Ask to check it again" in iii cloud begins with: the command that brought
/// it comes after.
const CHECK: &str = "check_fix:";

/// The order such a press is, for the worker to ask about.
pub(crate) fn check(command: &str) -> String {
    format!("{CHECK}{command}")
}

/// `remote::order`.
pub async fn state(ctx: &Ctx, req: RemoteOrderRequest) -> Result<RemoteOrderResponse, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    let press = req.work_id.strip_prefix(CHECK);
    let (taken, id) = match press {
        Some(command) => ("kind = 'chat.check_fix' AND id = ?1", command),
        None => ("kind = 'work.offer' AND target = ?1", &*req.work_id),
    };
    let taken = format!("SELECT 1 FROM remote_commands WHERE {taken} AND status = 'completed'");
    let accepted = ctx
        .store
        .with_conn(|c| c.prepare_cached(&taken)?.exists(params![id]))
        .map_err(|e| crate::functions::remote("database_error", e.to_string()))?;
    // The permissions it came through, as they are now: `federation::remote::offer` reads the same, and
    // `federation::chat::check_fix`.
    let grants = grants(&config::current(&ctx.policy));
    let may = match press {
        Some(_) => grants.chat && grants.remote_commands >= Control::Respond,
        None => {
            let agents = |kind: &String| kind == "agent.session";
            grants.accept_work_on && grants.accept_work.iter().any(agents)
        }
    };
    let permitted = may && shared(&ctx.store).contains_key(&req.project_id);
    Ok(RemoteOrderResponse {
        accepted,
        permitted,
    })
}
