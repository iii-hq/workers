//! `palette::*`, as they are called.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::bus::Bus;
use crate::engine::Engine;
use crate::list::{Group, List, Query, list};
use crate::recents::Recents;
use crate::row::{Kind, Offered, Row};
use crate::said::Said;

pub const SEARCH_FN: &str = "palette::search";
pub const PICKED_FN: &str = "palette::picked";

const SEARCH_DESCRIPTION: &str = "What a command palette (⌘K) lists for `query`, in groups to show in the order they \
     come. `rows` are the caller's own (its pages, commands, workspaces); to them are added this engine's chats, \
     workers and functions. With nothing typed the last picks lead, under Recent; with something typed the best match \
     leads, then the kinds in a fixed order. Call it at each key, and again with `messages` once typing pauses, for \
     the chats where it was said. Call palette::picked with the id of the row that was chosen.";
const PICKED_DESCRIPTION: &str = "Says that a row of a palette was chosen, so that it leads the next time one opens \
     with nothing typed, on every device of this engine. Leave out rows that delete or stop something: Enter on a \
     palette that just opened would do it again.";

/// Rows of a group when nobody says how many.
const LIMIT: usize = 50;
const MAX_LIMIT: usize = 500;
/// The longest id that is remembered.
const MAX_ID: usize = 1024;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SearchRequest {
    /// As typed. A first character may choose what is listed: `>` or `/`
    /// commands, `#` files, `@` chats. Not with `kinds`.
    #[serde(default)]
    pub query: String,
    /// Only these, as a filter of the palette chooses them. Left out:
    /// everything, but functions, which have to be asked for.
    pub kinds: Option<Vec<Kind>>,
    /// What the caller can open or do itself, in the order it would list it.
    #[serde(default)]
    pub rows: Vec<Offered>,
    /// Also the chats where the words were said, which may take seconds. The
    /// rest of the answer is the same as without it.
    #[serde(default)]
    pub messages: bool,
    /// Rows of a group at most. 50 when left out.
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchAnswer {
    pub groups: Vec<Group>,
    /// How many rows of each kind match, those not listed too: what a filter
    /// says beside its name.
    pub counts: BTreeMap<Kind, usize>,
    /// What did not answer in time, of `chats`, `workers`, `functions` and
    /// `messages`: its rows may be there and are not listed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<&'static str>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PickedRequest {
    /// The row's id.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PickedAnswer {
    /// Whether it outlives a restart of this worker: `false` without the state
    /// worker.
    pub kept: bool,
}

pub struct Palette {
    engine: Engine,
    said: Said,
    recents: Arc<Recents>,
}

impl Palette {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            engine: Engine::new(&bus),
            said: Said::new(bus.clone()),
            recents: Arc::new(Recents::new(bus)),
        }
    }

    pub async fn search(&self, request: SearchRequest) -> SearchAnswer {
        let query = Query::read(&request.query, request.kinds);
        let limit = request.limit.unwrap_or(LIMIT).min(MAX_LIMIT);
        let recent = async {
            match query.opens() {
                true => self.recents.ids().await,
                false => Vec::new(),
            }
        };
        let said = async {
            match request.messages {
                true => self.said.find(&query.text).await,
                false => Ok(Vec::new()),
            }
        };
        let found = self.engine.rows(query.opens());
        let ((found, mut missing), recent, said) = tokio::join!(found, recent, said);
        if said.is_err() {
            missing.push("messages");
        }
        let rows = request.rows.into_iter().map(Row::from).chain(found);
        let said = said.unwrap_or_default();
        let List { groups, counts } = list(&query, rows.collect(), said, &recent, limit);
        SearchAnswer {
            groups,
            counts,
            missing,
        }
    }

    pub async fn picked(&self, request: PickedRequest) -> Result<PickedAnswer, Error> {
        // As the caller has it: a row is found again by its whole id.
        let id = request.id;
        if id.trim().is_empty() || id.len() > MAX_ID {
            return Err(Error::Remote {
                code: "PALETTE_BAD_ID".into(),
                message: format!("a row's id is a text of 1 to {MAX_ID} bytes"),
                stacktrace: None,
            });
        }
        let kept = self.recents.pick(id, now_ms()).await;
        Ok(PickedAnswer { kept })
    }
}

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// Registers the functions. `title` is what a person calls each, in the iii app
/// and in the registry. A palette calls at each key, so their traces are not
/// listed.
pub fn register(iii: &IIIClient, palette: &Arc<Palette>) -> Vec<FunctionRef> {
    let (searches, picks) = (palette.clone(), palette.clone());
    vec![
        iii.register_function(
            SEARCH_FN,
            RegisterFunction::new_async(move |request: SearchRequest| {
                let palette = searches.clone();
                async move { Ok::<_, Error>(palette.search(request).await) }
            })
            .description(SEARCH_DESCRIPTION)
            .metadata(json!({ "title": "Search the palette", "trace_hidden": true })),
        ),
        iii.register_function(
            PICKED_FN,
            RegisterFunction::new_async(move |request: PickedRequest| {
                let palette = picks.clone();
                async move { palette.picked(request).await }
            })
            .description(PICKED_DESCRIPTION)
            .metadata(json!({ "title": "Remember what was picked", "trace_hidden": true })),
        ),
    ]
}
