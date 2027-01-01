//! `browser::wrong::read` / `detail`: what went wrong on the page a tab shows,
//! for the grid and the page's sheet (`crate::wrong`).

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{get_tab, handler_err};
use crate::session::Sessions;
use crate::wrong::{Detail, Wrong};

pub const WRONG_READ_ID: &str = "browser::wrong::read";
pub const WRONG_READ_DESC: &str = "Internal: what went wrong on the page a tab shows since it was opened, for a person who \
     looks at it: failed requests, and what its scripts threw or reported, each once, the latest \
     first. Neither wakes a sleeping tab nor keeps one awake. Agents use browser::network::read \
     and browser::console::read. Not an agent function.";
pub const WRONG_DETAIL_ID: &str = "browser::wrong::detail";
pub const WRONG_DETAIL_DESC: &str = "Internal: one row of browser::wrong::read in full: the request with its query and the first \
     2,000 characters of what the server answered, or the error's stack. kept is false when the \
     tab shows another page, or the answer is gone. Not an agent function.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WrongReadInput {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WrongReadOutput {
    /// The latest first, 50 at most. None while the tab sleeps: what it opens
    /// when it wakes is a new page.
    pub entries: Vec<Wrong>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WrongDetailInput {
    pub session_id: String,
    /// Of a row of `browser::wrong::read`.
    pub id: u64,
}

pub fn register(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        WRONG_READ_ID,
        RegisterFunction::new_async(move |req: WrongReadInput| {
            let sx = sx.clone();
            async move {
                get_tab(&sx, &req.session_id).await?;
                let entries = sx
                    .get(&req.session_id)
                    .map_or_else(Vec::new, |session| session.wrong.read());
                super::guard_closed(&sx, &crate::person::Asking::now(), &req.session_id).await?;
                Ok::<_, Error>(WrongReadOutput { entries })
            }
        })
        .description(WRONG_READ_DESC)
        // The answer carries what a page writes, and what a server answered.
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        WRONG_DETAIL_ID,
        RegisterFunction::new_async(move |req: WrongDetailInput| {
            let sx = sx.clone();
            async move {
                get_tab(&sx, &req.session_id).await?;
                match sx.get(&req.session_id) {
                    Some(session) => {
                        let detail = session.wrong_detail(req.id).await;
                        super::guard_closed(&sx, &crate::person::Asking::now(), &req.session_id)
                            .await?;
                        if !sx
                            .get(&req.session_id)
                            .is_some_and(|now| Arc::ptr_eq(&now, &session))
                        {
                            return Ok(Detail::default());
                        }
                        detail.map_err(handler_err)
                    }
                    None => Ok(Detail::default()),
                }
            }
        })
        .description(WRONG_DETAIL_DESC)
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
}
