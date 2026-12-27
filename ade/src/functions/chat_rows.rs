//! `ade::chat-rows::*` — what the rows of the chat list show, arranged by an
//! agent for a person who asked for it.
//!
//! `arrange` is for agents. It takes known names and places, nothing is kept
//! here, and a window shows it over what the person arranged, with an Undo on
//! the screen. The rest is the console's own: `read`, `shown`, and the doorbell
//! `on-changed`.
//!
//! Which arrangement a person has is each browser's own, so only a window can
//! say what a change made of it.

use std::collections::HashSet;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::doorbell;
use super::showing::{self, Showing, What};
use super::themes::{Done, asking_chat, no_others};

/// Called when an agent arranges the rows; the event is empty, re-read with
/// `read`.
pub const ON_CHANGED_FN: &str = "ade::chat-rows::on-changed";

/// What an agent reads about `arrange`.
const ARRANGE: &str = "Arrange what a row of the chat list shows, and where. Only when the person \
    asked for it, never on your own idea. Name only what moves; everything else stays. Items: \
    `title`, `project_icon`, `project_name`, `pull_request`, `issues`, `harness`, `sub_agents`, \
    `status` (time and status) and `spacer`. Lines: `top`, `middle`, `bottom` and `hidden`. What \
    comes after a `spacer` stands on the right; a `spacer` you name replaces the ones on its line. \
    `title` and `status` are refused for `hidden`: a row needs its title, and only the person can \
    hide the status, in Settings, Appearance, Chat rows. It shows where this chat is open, over \
    what the person arranged, with Undo and Keep. `arrangement` in the answer is what the rows \
    have now, in the form this function takes. Tell the person what `note` says. At most 4 changes \
    a minute, counted together with `ade::themes::set`.";

const MOST_ITEMS: usize = 24;
const ITEMS: [&str; 9] = [
    "title",
    "project_icon",
    "project_name",
    "pull_request",
    "issues",
    "harness",
    "sub_agents",
    "status",
    "spacer",
];
const LINES: [&str; 4] = ["top", "middle", "bottom", "hidden"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    Title,
    ProjectIcon,
    ProjectName,
    PullRequest,
    Issues,
    Harness,
    SubAgents,
    Status,
    Spacer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    Top,
    Middle,
    Bottom,
    Hidden,
}

#[derive(Debug, PartialEq)]
enum Refused {
    Invalid(String),
    TooMany(String),
}

fn remote(refused: Refused) -> Error {
    let (code, message) = match refused {
        Refused::Invalid(why) => ("CHAT_ROWS_INVALID", why),
        Refused::TooMany(why) => ("CHAT_ROWS_TOO_MANY", why),
    };
    Error::Remote {
        code: code.to_string(),
        message,
        stacktrace: None,
    }
}

/// The names are plain text here, so that a wrong one is refused with the names
/// there are, not with a parser's words.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveInput {
    #[schemars(with = "Item")]
    pub item: String,
    #[schemars(with = "Line")]
    pub line: String,
    /// Put it in front of this item, if that one is on the same line.
    #[serde(default)]
    #[schemars(with = "Option<Item>")]
    pub before: Option<String>,
    /// Its place in the line, counted from 0. Without `at` and `before` it goes
    /// to the end.
    #[serde(default)]
    pub at: Option<u32>,
    /// What isn't a field; see `no_others`.
    #[serde(flatten)]
    #[schemars(skip)]
    pub others: Map<String, Value>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ArrangeInput {
    /// Only what moves, in the order it is put in; at most 24. For the pull
    /// request at the top: `[{"item": "pull_request", "line": "top"}]`.
    #[serde(default)]
    pub items: Option<Vec<MoveInput>>,
    /// Whether all rows are equally tall.
    #[serde(default)]
    pub same_height: Option<bool>,
    /// Whether a long title takes a second line.
    #[serde(default)]
    pub title_wraps: Option<bool>,
    /// Start from the console's own arrangement; `items` move after that.
    #[serde(default)]
    pub reset: Option<bool>,
    /// The chat to show it in. iii names it itself when a chat calls this
    /// function directly; give the id in a call from code, a pipe or the CLI.
    #[serde(default)]
    pub session_id: Option<String>,
    /// What isn't a field; see `no_others`.
    #[serde(flatten)]
    #[schemars(skip)]
    pub others: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Move {
    pub item: Item,
    pub line: Line,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u32>,
}

/// What an agent changes, checked. The window applies it to what it shows.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Rearrange {
    pub items: Vec<Move>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_height: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_wraps: Option<bool>,
    pub reset: bool,
}

fn quoted(names: &[&str]) -> String {
    let names: Vec<_> = names.iter().map(|name| format!("`{name}`")).collect();
    names.join(", ")
}

fn named<T: DeserializeOwned>(kind: &str, name: &str, all: &[&str]) -> Result<T, String> {
    serde_json::from_value(name.into()).map_err(|_| {
        let name: String = name.chars().take(40).collect();
        format!(
            "there is no {kind} `{name}`; the {kind}s are {}",
            quoted(all)
        )
    })
}

/// Why an agent can't put `item` on `line`.
fn kept_from(item: Item, line: Line) -> Option<&'static str> {
    match (item, line) {
        (Item::Title, Line::Hidden) => Some(
            "`title` can not be `hidden`, a row needs it; it can go on `top`, `middle` or `bottom`",
        ),
        (Item::Status, Line::Hidden) => Some(
            "`status` can not be `hidden` by an agent, because it says when a chat waits for the \
             person; only they can hide it, in Settings, Appearance, Chat rows",
        ),
        (Item::Spacer, Line::Hidden) => {
            Some("a `spacer` can not be `hidden`; it can go on `top`, `middle` or `bottom`")
        }
        _ => None,
    }
}

fn checked_move(input: MoveInput) -> Result<Move, String> {
    let item = named("item", &input.item, &ITEMS)?;
    let line = named("line", &input.line, &LINES)?;
    let before = input
        .before
        .map(|name| named("item", &name, &ITEMS))
        .transpose()?;
    if before.is_some() && input.at.is_some() {
        return Err(format!(
            "`{}` has both `before` and `at`; give one of them",
            input.item
        ));
    }
    if let Some(why) = kept_from(item, line) {
        return Err(why.to_string());
    }
    Ok(Move {
        item,
        line,
        before,
        at: input.at,
    })
}

fn checked(input: ArrangeInput) -> Result<Rearrange, String> {
    no_others(
        &input.others,
        "`items`, `same_height`, `title_wraps`, `reset` and `session_id`",
    )?;
    let wrong = |why: String| format!("{why}. Nothing was changed");
    let moves = input.items.unwrap_or_default();
    if moves.len() > MOST_ITEMS {
        return Err(wrong(format!(
            "`items` has {} entries, the most is {MOST_ITEMS}",
            moves.len()
        )));
    }
    let mut seen = HashSet::new();
    let mut items = Vec::with_capacity(moves.len());
    for one in moves {
        no_others(&one.others, "`item`, `line`, `before` and `at` in `items`")?;
        let name = one.item.clone();
        let one = checked_move(one).map_err(wrong)?;
        if one.item != Item::Spacer && !seen.insert(one.item) {
            return Err(wrong(format!(
                "`{name}` is in `items` twice; only a `spacer` can repeat"
            )));
        }
        items.push(one);
    }
    let reset = input.reset.unwrap_or_default();
    if items.is_empty() && !reset && input.same_height.is_none() && input.title_wraps.is_none() {
        return Err(wrong(
            "there is nothing to change; give `items`, `same_height`, `title_wraps` or `reset`"
                .into(),
        ));
    }
    Ok(Rearrange {
        items,
        same_height: input.same_height,
        title_wraps: input.title_wraps,
        reset,
    })
}

/// Names and small numbers only: a window's words go back to an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placed {
    pub item: Item,
    pub line: Line,
    pub at: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Arrangement {
    /// Every item in its place. `status` is missing while the person hides it.
    pub items: Vec<Placed>,
    pub same_height: bool,
    pub title_wraps: bool,
}

/// The arrangement as `arrange` takes it back. A person can hide the status and
/// an agent can't, so a hidden one is left out: not named, it stays hidden. One
/// longer than `arrange` takes isn't given at all, rather than in part.
fn given_back(mut arrangement: Arrangement) -> Option<Arrangement> {
    arrangement
        .items
        .retain(|placed| kept_from(placed.item, placed.line).is_none());
    (arrangement.items.len() <= MOST_ITEMS).then_some(arrangement)
}

/// What a window says about the change it took.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Seen {
    arrangement: Arrangement,
    /// False when the rows were like that already.
    changed: bool,
    /// Whether the list shows compact rows.
    compact: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ArrangeOutput {
    /// Whether a window that has this chat open has this arrangement now.
    pub shown: bool,
    /// Whether that window's rows were different before.
    pub changed: bool,
    /// What the rows have now, in the form `arrange` takes. Missing when no
    /// window took the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrangement: Option<Arrangement>,
    /// What happened, to tell the person.
    pub note: String,
}

fn answer(seen: Option<Seen>, named: bool) -> ArrangeOutput {
    let Some(seen) = seen else {
        let note = if named {
            "No open window shows this chat, so nothing changed on a screen. The person can \
             arrange the rows in Settings, Appearance, Chat rows."
        } else {
            "The call names no chat, so nothing changed on a screen. Call this function directly \
             from the chat, or give `session_id`."
        };
        return ArrangeOutput {
            shown: false,
            changed: false,
            arrangement: None,
            note: note.into(),
        };
    };
    let mut note = if seen.changed {
        "The chat list has it now where this chat is open.".to_string()
    } else {
        "That is how the rows are already, so nothing changed.".to_string()
    };
    if seen.compact {
        note += " The list shows compact rows, which stay on one line, so only what is hidden \
                 or shown again can be seen there; the rest shows once the person chooses \
                 detailed rows.";
    }
    if seen.changed {
        note += " Undo beside it brings back what the person had.";
    }
    ArrangeOutput {
        shown: true,
        changed: seen.changed,
        arrangement: given_back(seen.arrangement),
        note,
    }
}

async fn arrange(
    showing: &Showing,
    bell: &watch::Sender<()>,
    input: ArrangeInput,
    asking: Option<String>,
    watched: bool,
) -> Result<ArrangeOutput, Refused> {
    let rows = checked(input).map_err(Refused::Invalid)?;
    let _turn = showing.turn.lock().await;
    showing.room().map_err(Refused::TooMany)?;
    showing.count();
    let named = asking.is_some();
    let seen = match asking.filter(|_| watched) {
        Some(session_id) => {
            let change = showing.begin(&session_id, What::Rows(rows));
            bell.send_replace(());
            match showing.wait(&change).await {
                Some(showing::Seen::Rows(seen)) => Some(seen),
                _ => None,
            }
        }
        None => None,
    };
    Ok(answer(seen, named))
}

/// An arrangement on its way to the windows that show the asking chat.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Change {
    pub id: String,
    pub session_id: String,
    #[serde(flatten)]
    pub rows: Rearrange,
}

/// The arrangement windows can still take; never a theme.
fn current(showing: &Showing) -> Option<Change> {
    let change = showing.current()?;
    let What::Rows(rows) = change.what else {
        return None;
    };
    Some(Change {
        id: change.id,
        session_id: change.session_id,
        rows,
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ReadInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadOutput {
    /// What an agent wants to change right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShownInput {
    /// The `change.id` of `ade::chat-rows::read`.
    pub change: String,
    /// What the window's rows have with the change.
    pub arrangement: Arrangement,
    /// Whether they were different before.
    pub changed: bool,
    /// Whether the window's list shows compact rows.
    pub compact: bool,
}

pub(super) fn register(iii: &Arc<IIIClient>, showing: Arc<Showing>) {
    // Its own, not the themes': their file may be broken, and their windows
    // would read all themes again for a row.
    let bell = Arc::new(watch::Sender::new(()));
    doorbell::register(
        iii,
        ON_CHANGED_FN,
        "Called when an agent arranges the chat rows. Each new observer also gets one call of its \
         own as soon as it is active (metadata for_observer). The event is empty; re-read with \
         ade::chat-rows::read.",
        bell.subscribe(),
    );

    let (windows, client) = (showing.clone(), iii.clone());
    iii.register_function(
        "ade::chat-rows::arrange",
        RegisterFunction::new_async(move |mut input: ArrangeInput| {
            let (showing, bell, iii) = (windows.clone(), bell.clone(), client.clone());
            async move {
                let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
                let asking = asking_chat(metadata.as_ref(), input.session_id.take());
                let watched = iii.is_observed(ON_CHANGED_FN);
                arrange(&showing, &bell, input, asking, watched)
                    .await
                    .map_err(remote)
            }
        })
        .description(ARRANGE),
    );

    let windows = showing.clone();
    iii.register_function(
        "ade::chat-rows::read",
        RegisterFunction::new_async(move |_: ReadInput| {
            let change = current(&windows);
            async move { Ok::<_, Error>(ReadOutput { change }) }
        })
        .description(
            "Internal: the change of the chat rows an agent wants to show right now. Agents use \
             `ade::chat-rows::arrange`.",
        )
        .metadata(json!({ "internal": true })),
    );

    iii.register_function(
        "ade::chat-rows::shown",
        RegisterFunction::new_async(move |input: ShownInput| {
            let seen = showing::Seen::Rows(Seen {
                arrangement: input.arrangement,
                changed: input.changed,
                compact: input.compact,
            });
            let ok = showing.take(&input.change, seen);
            async move { Ok::<_, Error>(Done { ok }) }
        })
        .description(
            "Internal: a browser window that has the asking chat open is about to show an agent's \
             arrangement of the chat rows.",
        )
        .metadata(json!({ "internal": true })),
    );
}

#[cfg(test)]
mod tests;
