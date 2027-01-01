//! `ade::workspace::*` — open, list, and close workspace screens over
//! the bus, plus the `get`/`set` pair the SPA persists the strip through.
//!
//! The workspace layout (tabs, columns, screens, active pointer) is
//! server-persisted in `<data_dir>/workspace.json` ([`WorkspaceStore`]). Every
//! write calls `ade::workspace::on-changed`, which each connected browser
//! observes to re-read at once, so a caller that writes it is showing the
//! human something next to the conversation. It is ephemeral per-instance
//! state — deliberately NOT part of the `console` configuration entry, whose
//! YAML is meant to be committed. These functions wrap the read-modify-write
//! with the same placement rules the SPA uses (`web/src/lib/workspace-tabs.ts`);
//! the shared fixture `web/src/lib/workspace-open.fixtures.json` keeps both
//! sides honest.
//!
//! Document shape (the SPA reads and writes exactly this):
//!
//! ```json
//! { "tabs": [ { "id", "name"?, "columns", "screens", "paneIds"?, "sizes"? } ],
//!   "activeTabId": "tab-…", "activatedAt": 1710000000000, "activatedBy": "browser",
//!   "revision": 7 }
//! ```
//!
//! `revision` belongs to the store: every write stamps it, and `set` refuses
//! a copy computed from an older one (`WORKSPACE_CONFLICT`).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use iii_calling_chat::{Call, SESSION_STAMP};
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, Observer, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::chat_panels::{self, ChatPanelSummary};
use super::traces_filter::TracesFilter;
use crate::for_observer;
use crate::workspace_store::{self, WorkspaceStore};

pub const CHAT_SCREEN: &str = "chat";
pub const CHAT_SESSION_SCREEN_PREFIX: &str = "chat:";
pub const EXT_SCREEN_PREFIX: &str = "ext:";
const TRACES_SCREEN: &str = chat_panels::TRACES;
pub const ROUTED_SCREENS: [&str; 2] = [TRACES_SCREEN, "workers"];
pub const MAX_COLUMNS: usize = 64;

const CODE_INVALID_SCREEN: &str = "WORKSPACE_INVALID_SCREEN";
const CODE_INVALID_SIZES: &str = "WORKSPACE_INVALID_SIZES";
const CODE_INVALID_LAYOUT: &str = "WORKSPACE_INVALID_LAYOUT";
const CODE_INVALID_PLACEMENT: &str = "WORKSPACE_INVALID_PLACEMENT";
const CODE_NO_CHAT: &str = "WORKSPACE_NO_CHAT";
const CODE_INVALID_FILTER: &str = "WORKSPACE_INVALID_FILTER";
const CODE_UNAVAILABLE: &str = "WORKSPACE_UNAVAILABLE";
const CODE_CONFLICT: &str = "WORKSPACE_CONFLICT";

/// Called after every layout write; the event is empty, re-read with `list`.
pub const ON_CHANGED_FN: &str = "ade::workspace::on-changed";
const RING_GAP: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tab {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u64>,
    pub screens: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<Vec<f64>>,
    /// Keys this worker does not model are carried through untouched, so a
    /// newer SPA field survives a write from here.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Tab {
    pub fn column_count(&self) -> usize {
        let explicit = self.columns.map(|c| c as usize);
        let count = explicit.unwrap_or(self.screens.len());
        count.clamp(1, MAX_COLUMNS)
    }

    fn normalized_screens(&self, columns: usize) -> Vec<Option<String>> {
        (0..columns)
            .map(|i| self.screens.get(i).cloned().flatten())
            .collect()
    }

    fn normalized_sizes(&self, columns: usize) -> Vec<f64> {
        if let Some(stored) = &self.sizes
            && stored.len() == columns
            && stored.iter().all(|s| s.is_finite() && *s > 0.0)
        {
            let total: f64 = stored.iter().sum();
            return stored.iter().map(|s| s / total).collect();
        }
        vec![1.0 / columns as f64; columns]
    }

    /// Stable pane identities introduced by newer Console clients. Keep the
    /// field tolerant in `rest` so malformed future/legacy values never make
    /// the whole tab unreadable, but normalize it before structural writes.
    fn normalized_pane_ids(&self, columns: usize) -> Vec<String> {
        let stored = self
            .rest
            .get("paneIds")
            .and_then(Value::as_array)
            .and_then(|values| {
                if values.len() != columns {
                    return None;
                }
                let ids: Option<Vec<String>> = values
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .filter(|id| !id.is_empty())
                            .map(str::to_string)
                    })
                    .collect();
                ids.filter(|ids| ids.iter().collect::<HashSet<_>>().len() == ids.len())
            });
        stored.unwrap_or_else(|| {
            (0..columns)
                .map(|index| format!("{}:pane:{index}", self.id))
                .collect()
        })
    }

    pub fn has_screen(&self, screen: &str) -> bool {
        self.screen_column(screen).is_some()
    }

    fn screen_column(&self, screen: &str) -> Option<usize> {
        self.screens
            .iter()
            .position(|s| s.as_deref() == Some(screen))
    }

    fn is_default_layout(&self) -> bool {
        self.screens.first().and_then(Option::as_deref) == Some(CHAT_SCREEN)
            && self.screens.get(1).and_then(Option::as_deref) == Some("traces")
    }

    fn with_layout(
        &self,
        screens: Vec<Option<String>>,
        sizes: Option<Vec<f64>>,
        pane_ids: Option<Vec<String>>,
    ) -> Tab {
        let mut rest = self.rest.clone();
        if let Some(pane_ids) = pane_ids {
            rest.insert("paneIds".to_string(), json!(pane_ids));
        }
        Tab {
            id: self.id.clone(),
            name: self.name.clone(),
            columns: Some(screens.len() as u64),
            screens,
            sizes,
            rest,
        }
    }
}

pub fn is_valid_screen(screen: &str) -> bool {
    is_chat_screen(screen)
        || ROUTED_SCREENS.contains(&screen)
        || screen
            .strip_prefix(EXT_SCREEN_PREFIX)
            .is_some_and(|id| !id.is_empty())
}

pub fn session_id_for_chat_screen(screen: &str) -> Option<&str> {
    screen
        .strip_prefix(CHAT_SESSION_SCREEN_PREFIX)
        .filter(|session_id| !session_id.is_empty())
}

pub fn is_chat_screen(screen: &str) -> bool {
    screen == CHAT_SCREEN || session_id_for_chat_screen(screen).is_some()
}

/// A stored screen as it reads today (the SPA's `MIGRATED_SCREENS`).
fn migrate_screen(screen: Option<String>) -> Option<String> {
    match screen.as_deref() {
        Some("configuration") => None,
        Some("worktrees") => Some("ext:worktree".to_string()),
        Some(s @ ("memory" | "browser" | "github")) => Some(format!("{EXT_SCREEN_PREFIX}{s}")),
        // The catalog's Observers page was `triggers` before 0.26.
        Some("ext:triggers") => Some("ext:observers".to_string()),
        _ => screen,
    }
}

fn is_valid_tab(tab: &Tab) -> bool {
    !tab.id.is_empty()
        && tab.screens.len() <= MAX_COLUMNS
        && tab.screens.iter().flatten().all(|s| is_valid_screen(s))
        && tab
            .columns
            .is_none_or(|c| (1..=MAX_COLUMNS as u64).contains(&c))
        && tab.sizes.as_ref().is_none_or(|sizes| {
            sizes.len() <= MAX_COLUMNS && sizes.iter().all(|s| s.is_finite() && *s > 0.0)
        })
}

fn parse_tab(raw: &Value) -> Option<Tab> {
    let mut tab = serde_json::from_value::<Tab>(raw.clone()).ok()?;
    tab.screens = tab.screens.into_iter().map(migrate_screen).collect();
    is_valid_tab(&tab).then_some(tab)
}

pub fn raw_tabs(value: &Value) -> Vec<Value> {
    value
        .pointer("/tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn parse_tabs(value: &Value) -> Vec<Tab> {
    raw_tabs(value).iter().filter_map(parse_tab).collect()
}

/// Write `next` back over the stored array: a tab this worker changed is
/// re-serialized, every other stored entry (including ones this worker could
/// not parse) is kept byte-for-byte, and tabs new in `next` are appended.
pub fn merge_tabs(raw: &[Value], next: &[Tab]) -> Vec<Value> {
    let mut pending: Vec<&Tab> = next.iter().collect();
    let mut out: Vec<Value> = raw
        .iter()
        .map(|entry| {
            let Some(original) = parse_tab(entry) else {
                return entry.clone();
            };
            let Some(index) = pending.iter().position(|t| t.id == original.id) else {
                return entry.clone();
            };
            let tab = pending.remove(index);
            if *tab == original {
                entry.clone()
            } else {
                json!(tab)
            }
        })
        .collect();
    out.extend(pending.into_iter().map(|tab| json!(tab)));
    out
}

pub fn parse_active_tab_id(value: &Value) -> Option<String> {
    value
        .pointer("/activeTabId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

pub fn default_tabs() -> Vec<Tab> {
    vec![Tab {
        id: "tab-home".to_string(),
        name: None,
        columns: Some(2),
        screens: vec![Some(CHAT_SCREEN.to_string()), Some("traces".to_string())],
        sizes: None,
        rest: Map::new(),
    }]
}

/// The SPA's `resolveActiveTab`: the pointed tab, else the chat + traces
/// tab, else the first one.
pub fn resolve_active<'a>(tabs: &'a [Tab], pointer: Option<&str>) -> Option<&'a Tab> {
    tabs.iter()
        .find(|t| Some(t.id.as_str()) == pointer)
        .or_else(|| tabs.iter().find(|t| t.is_default_layout()))
        .or_else(|| tabs.first())
}

/// Write the layout back over the stored document. `moved` says the caller
/// changed the resolved pointer: only then is it stamped as a function
/// activation so live browsers follow it; housekeeping writes keep whatever
/// provenance the last writer left, exactly like the SPA's writes. Keys this
/// worker does not model are carried through untouched.
pub fn with_layout(value: Value, tabs: &[Value], active_tab_id: &str, moved: bool) -> Value {
    with_layout_at(value, tabs, active_tab_id, moved, now_ms())
}

pub fn with_layout_at(
    value: Value,
    tabs: &[Value],
    active_tab_id: &str,
    moved: bool,
    now: i64,
) -> Value {
    let mut layout = match value {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    layout.insert("tabs".to_string(), json!(tabs));
    if moved {
        layout.insert("activeTabId".to_string(), json!(active_tab_id));
        layout.insert("activatedAt".to_string(), json!(now));
        layout.insert("activatedBy".to_string(), json!("function"));
    } else if !layout.contains_key("activeTabId") {
        layout.insert("activeTabId".to_string(), json!(active_tab_id));
    }
    Value::Object(layout)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Which side of the anchor column a new column lands on.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Right,
    Left,
}

/// Where the caller wants the screen to land.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum PlacementRequest {
    /// Reuse a tab already showing the screen, else place it beside
    /// `relative_to` (in the tab showing it when it is a named screen, the
    /// active tab otherwise), else open a fresh tab.
    #[default]
    Auto,
    /// Always open a fresh tab, even when the screen is mounted elsewhere and
    /// even when the active tab has room.
    NewTab,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// The screen was already mounted; that tab was reused.
    Existing,
    /// Placed into an empty column of the active tab.
    EmptyColumn,
    /// A new column was added to the active tab.
    NewColumn,
    /// The active tab was full; a fresh tab was created.
    NewTab,
    /// It is the calling chat's own panel, beside that chat wherever it is on
    /// screen; no tab's columns changed.
    ChatPanel,
}

/// Whose a page is.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BelongsTo {
    /// The calling chat's: on screen only beside it.
    Chat,
    /// Every chat's: a column of the tab.
    Workspace,
}

#[derive(Debug, Clone)]
pub struct Opened {
    /// `None` when the layout did not change.
    pub tabs: Option<Vec<Tab>>,
    pub tab_id: String,
    pub column: usize,
    pub placement: Placement,
    pub screens: Vec<Option<String>>,
}

/// Place `screen` beside chat in `tab`: the column right after chat when it
/// is empty, else any empty column, else a new column after chat. `None`
/// when the tab is full.
/// The anchor's column. `chat` matches whichever chat screen is mounted
/// (plain or session-pinned); every other value is matched exactly.
fn anchor_column(screens: &[Option<String>], relative_to: &str) -> Option<usize> {
    if relative_to == CHAT_SCREEN {
        return screens
            .iter()
            .position(|s| s.as_deref().is_some_and(is_chat_screen));
    }
    screens
        .iter()
        .position(|s| s.as_deref() == Some(relative_to))
}

fn place_beside(
    tab: &Tab,
    screen: &str,
    relative_to: &str,
    direction: Direction,
    new_pane_id: impl FnOnce() -> String,
) -> Option<(Tab, usize, Placement)> {
    let columns = tab.column_count();
    let mut screens = tab.normalized_screens(columns);
    let anchor = anchor_column(&screens, relative_to);
    // An empty column next to the anchor, on the asked-for side, before any
    // other empty one: the caller said where it wants this.
    let adjacent_empty = anchor
        .and_then(|i| match direction {
            Direction::Right => Some(i + 1),
            Direction::Left => i.checked_sub(1),
        })
        .filter(|&i| i < columns && screens[i].is_none());
    let empty = adjacent_empty.or_else(|| screens.iter().position(Option::is_none));
    if let Some(index) = empty {
        screens[index] = Some(screen.to_string());
        return Some((
            tab.with_layout(screens, tab.sizes.clone(), None),
            index,
            Placement::EmptyColumn,
        ));
    }
    if columns >= MAX_COLUMNS {
        return None;
    }
    // No anchor mounted: the screen still has to go somewhere, and the end is
    // the one place that displaces nothing.
    let insert_at = match (anchor, direction) {
        (Some(i), Direction::Right) => i + 1,
        (Some(i), Direction::Left) => i,
        (None, _) => columns,
    };
    screens.insert(insert_at, Some(screen.to_string()));
    let mut pane_ids = tab.normalized_pane_ids(columns);
    pane_ids.insert(insert_at, new_pane_id());
    let new_fraction = 1.0 / (columns + 1) as f64;
    let mut sizes: Vec<f64> = tab
        .normalized_sizes(columns)
        .into_iter()
        .map(|s| s * (1.0 - new_fraction))
        .collect();
    sizes.insert(insert_at, new_fraction);
    Some((
        tab.with_layout(screens, Some(sizes), Some(pane_ids)),
        insert_at,
        Placement::NewColumn,
    ))
}

/// Stay on the active tab when it already shows the screen, else reuse the
/// tab that does; otherwise place it beside `relative_to`, on the `direction`
/// side; otherwise open a fresh tab. Existing screens are never replaced.
///
/// A named anchor (anything but the generic `chat`) is looked for in every
/// tab, the active one first: the caller asked for a spot beside a screen it
/// can see, and the active pointer is whichever browser clicked last. The
/// generic `chat` anchor, which most tabs show, stays on the active tab.
pub fn open_screen(
    tabs: &[Tab],
    active_tab_id: &str,
    screen: &str,
    relative_to: &str,
    direction: Direction,
    new_id: impl FnOnce() -> String,
    new_pane_id: impl FnOnce() -> String,
) -> Opened {
    let active = tabs
        .iter()
        .find(|t| t.id == active_tab_id)
        .or_else(|| tabs.first());
    let mounted = active
        .filter(|t| t.has_screen(screen))
        .or_else(|| tabs.iter().find(|t| t.has_screen(screen)));
    if let Some(existing) = mounted {
        return Opened {
            tabs: None,
            tab_id: existing.id.clone(),
            column: existing.screen_column(screen).unwrap_or(0),
            placement: Placement::Existing,
            screens: existing.normalized_screens(existing.column_count()),
        };
    }
    let holds_anchor = |tab: &Tab| {
        anchor_column(&tab.normalized_screens(tab.column_count()), relative_to).is_some()
    };
    let target = if relative_to == CHAT_SCREEN {
        active
    } else {
        active
            .filter(|tab| holds_anchor(tab))
            .or_else(|| tabs.iter().find(|tab| holds_anchor(tab)))
            .or(active)
    };
    if let Some((placed, column, placement)) =
        target.and_then(|tab| place_beside(tab, screen, relative_to, direction, new_pane_id))
    {
        let placed_id = placed.id.clone();
        let mut next = tabs.to_vec();
        if let Some(slot) = next.iter_mut().find(|t| t.id == placed_id) {
            *slot = placed;
        }
        let tab = next
            .iter()
            .find(|t| t.id == placed_id)
            .expect("placed tab is in next");
        return Opened {
            tab_id: tab.id.clone(),
            column,
            placement,
            screens: tab.normalized_screens(tab.column_count()),
            tabs: Some(next),
        };
    }
    open_in_new_tab(tabs, screen, new_id)
}

/// A fresh tab carrying `screen`, appended after the ones that exist. Every
/// screen but chat gets a chat column beside it, so a new tab is never a lone
/// panel with no conversation next to it.
pub fn open_in_new_tab(tabs: &[Tab], screen: &str, new_id: impl FnOnce() -> String) -> Opened {
    let (screens, column) = if is_chat_screen(screen) {
        (vec![Some(screen.to_string())], 0)
    } else {
        (
            vec![Some(CHAT_SCREEN.to_string()), Some(screen.to_string())],
            1,
        )
    };
    let tab = Tab {
        id: new_id(),
        name: None,
        columns: Some(screens.len() as u64),
        screens,
        sizes: None,
        rest: Map::new(),
    };
    let mut next = tabs.to_vec();
    let tab_id = tab.id.clone();
    let screens = tab.screens.clone();
    next.push(tab);
    Opened {
        tabs: Some(next),
        tab_id,
        column,
        placement: Placement::NewTab,
        screens,
    }
}

/// Detach `screen` from every tab that mounts it. A multi-column tab drops
/// the column; a single-column tab keeps the (now empty) column.
pub fn close_screen(tabs: &[Tab], screen: &str) -> (Vec<Tab>, Vec<String>) {
    let mut touched = Vec::new();
    let tabs = tabs
        .iter()
        .map(|tab| {
            let Some(index) = tab.screen_column(screen) else {
                return tab.clone();
            };
            touched.push(tab.id.clone());
            let columns = tab.column_count();
            if columns <= 1 {
                return tab.with_layout(vec![None], tab.sizes.clone(), None);
            }
            let screens = tab
                .normalized_screens(columns)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, s)| s)
                .collect();
            let kept: Vec<f64> = tab
                .normalized_sizes(columns)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, s)| s)
                .collect();
            let total: f64 = kept.iter().sum();
            let pane_ids = tab
                .normalized_pane_ids(columns)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, id)| id)
                .collect();
            tab.with_layout(
                screens,
                Some(kept.into_iter().map(|s| s / total).collect()),
                Some(pane_ids),
            )
        })
        .collect();
    (tabs, touched)
}

fn new_tab_id() -> String {
    format!("tab-{}", uuid::Uuid::new_v4())
}

fn new_pane_id() -> String {
    format!("pane-{}", uuid::Uuid::new_v4())
}

fn remote(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

fn validated_screen(raw: &str) -> Result<String, Error> {
    let screen = raw.trim();
    if is_valid_screen(screen) {
        Ok(screen.to_string())
    } else {
        Err(remote(
            CODE_INVALID_SCREEN,
            format!(
                "screen '{screen}' is not `chat`, `chat:<session-id>`, `traces`, `workers`, or `ext:<page-id>`"
            ),
        ))
    }
}

/// Column widths for a tab of `columns` columns: one positive, finite number
/// each, normalized by their sum. Rejected rather than ignored — a list that
/// does not match the layout is a caller bug, and silently dropping it would
/// report success for a width that never landed.
fn validated_sizes(sizes: &[f64], columns: usize) -> Result<Vec<f64>, Error> {
    if sizes.len() != columns {
        return Err(remote(
            CODE_INVALID_SIZES,
            format!(
                "`sizes` must carry one width per column: got {}, the tab has {columns}",
                sizes.len()
            ),
        ));
    }
    if sizes.iter().any(|s| !s.is_finite() || *s <= 0.0) {
        return Err(remote(
            CODE_INVALID_SIZES,
            "every entry of `sizes` must be a finite number greater than zero",
        ));
    }
    // Widths large enough to overflow the sum would normalize to zero, which
    // the parser later rejects as an invalid tab.
    let total: f64 = sizes.iter().sum();
    if !total.is_finite() {
        return Err(remote(
            CODE_INVALID_SIZES,
            "the entries of `sizes` are too large to normalize",
        ));
    }
    // A finite sum is not enough: `[f64::MAX, f64::MIN_POSITIVE]` clears every
    // check above and still divides down to `0.0`, which `is_valid_tab` later
    // refuses — the tab would be stored and then read back as unparseable.
    let normalized: Vec<f64> = sizes.iter().map(|s| s / total).collect();
    if normalized.iter().any(|s| !s.is_finite() || *s <= 0.0) {
        return Err(remote(
            CODE_INVALID_SIZES,
            "the entries of `sizes` are too far apart to normalize",
        ));
    }
    Ok(normalized)
}

fn validated_screen_target(
    raw_screen: &str,
    raw_session_id: Option<&str>,
) -> Result<String, Error> {
    let screen = raw_screen.trim();
    let Some(raw_session_id) = raw_session_id else {
        return validated_screen(screen);
    };
    if screen != CHAT_SCREEN {
        return Err(remote(
            CODE_INVALID_SCREEN,
            "`session_id` is only allowed when `screen` is `chat`",
        ));
    }
    let session_id = raw_session_id.trim();
    if session_id.is_empty() {
        return Err(remote(
            CODE_INVALID_SCREEN,
            "`session_id` must not be empty",
        ));
    }
    Ok(format!("{CHAT_SESSION_SCREEN_PREFIX}{session_id}"))
}

struct Layout {
    value: Value,
    raw: Vec<Value>,
    tabs: Vec<Tab>,
    active_tab_id: String,
}

impl Layout {
    /// `activate` stamps a function activation even when the pointer stays:
    /// every browser follows it, not only those whose pointer it moves.
    async fn store(
        self,
        store: &WorkspaceStore,
        tabs: &[Tab],
        active_tab_id: &str,
        activate: bool,
    ) -> Result<(), Error> {
        let merged = merge_tabs(&self.raw, tabs);
        let moved = activate || active_tab_id != self.active_tab_id;
        store
            .save(&with_layout(self.value, &merged, active_tab_id, moved))
            .await
            .map_err(|e| remote(CODE_UNAVAILABLE, e))
    }
}

async fn load_layout(store: &WorkspaceStore) -> Result<Layout, Error> {
    let value = store
        .load()
        .await
        .map_err(|e| remote(CODE_UNAVAILABLE, e))?
        .unwrap_or_else(|| json!({}));
    let raw = raw_tabs(&value);
    let mut tabs: Vec<Tab> = raw.iter().filter_map(parse_tab).collect();
    if tabs.is_empty() {
        tabs = default_tabs();
    }
    let pointer = parse_active_tab_id(&value);
    let active_tab_id = resolve_active(&tabs, pointer.as_deref())
        .map(|t| t.id.clone())
        .unwrap_or_else(|| default_tabs()[0].id.clone());
    Ok(Layout {
        value,
        raw,
        tabs,
        active_tab_id,
    })
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSummary {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub columns: usize,
    /// One entry per column; `null` is an empty column.
    pub screens: Vec<Option<String>>,
    /// One fraction per column, summing to 1. Equal widths when the stored
    /// layout has none, or has a list that does not match the column count —
    /// the same normalization the browser renders from.
    pub sizes: Vec<f64>,
    pub active: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// The conversation to report `chat_panels` for: an agent in a shell
    /// passes `$III_SESSION_ID`. A call from a harness turn carries it by
    /// itself, and that wins.
    #[serde(default)]
    pub conversation_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub tabs: Vec<TabSummary>,
    pub active_tab_id: String,
    /// The calling chat's own panels, drawn beside it and not part of `tabs`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chat_panels: Vec<ChatPanelSummary>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenInput {
    /// `chat`, `traces`, `workers`, or `ext:<page-id>` for a worker page.
    pub screen: String,
    /// With `screen: "chat"`, pin the panel to this conversation session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The screen the new column lands next to, in the same vocabulary as
    /// `screen`. Defaults to `chat`, which matches whichever chat panel the
    /// active tab shows. A named screen is looked for in every tab, the
    /// active one first, and the column lands in the tab showing it. A screen
    /// that is not mounted anywhere puts the column at the end of the active
    /// tab.
    #[serde(default)]
    pub relative_to: Option<String>,
    /// Which side of `relative_to` to land on: `right` (default) or `left`.
    #[serde(default)]
    pub direction: Option<Direction>,
    /// Column widths for the tab AFTER this call — one positive number per
    /// column, normalized by their sum. Applied in the same write that places
    /// the screen, so there is no window for another writer in between. Omit
    /// to let the ADE worker share the widths out. A conversation's own panel
    /// (`belongs_to`) takes the same, or just two: the chat's and the panel's, in
    /// screen order.
    #[serde(default)]
    pub sizes: Option<Vec<f64>>,
    /// Make the tab holding the screen the active one in every connected
    /// browser (default true), even when it already was the active tab.
    #[serde(default)]
    pub activate: Option<bool>,
    /// `auto` (default) reuses a tab already showing the screen; `new-tab`
    /// always opens a fresh one. Pair `new-tab` with `activate: false` to put
    /// a screen aside without moving the operator off the tab they are on.
    #[serde(default)]
    pub placement: Option<PlacementRequest>,
    /// The conversation this is shown for: an agent in a shell passes
    /// `$III_SESSION_ID`. A call from a harness turn carries it by itself,
    /// and that wins. For a sub-agent or a side chat it is shown beside the
    /// chat that one is part of. Without one, a page that would be the
    /// chat's opens as a column every chat shows.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Whose the page is: `chat` shows it only beside the calling
    /// conversation, `workspace` beside every one. Left out, the page says it
    /// itself: `ext:browser` and `ext:ide` are the chat's, and so is any page
    /// registered as such once a browser has loaded it; every other screen is
    /// shared. A page a tab already shares is reused there, and `traces` and
    /// `workers` are always shared (but see `traces` below). An explicit
    /// `chat` is refused for those, with `placement: new-tab`, without a known
    /// conversation, and while `tabs.follow_chat` is off.
    #[serde(default)]
    pub belongs_to: Option<BelongsTo>,
    /// Only with `screen: "traces"`, and without `placement` and `belongs_to`:
    /// open Traces as the calling conversation's own panel, with this filter.
    /// For when the person wants to look for themselves at a part of what this
    /// conversation did: where something failed, where a function was called,
    /// everything since a certain time. A trace is a whole message of theirs
    /// with all that was done for it, so single calls are no rows of their
    /// own. A trace has to match every field you give. One call shows all that
    /// do; the next call with a filter replaces this one. The panel lists what
    /// this conversation did: for something that ran elsewhere every filter
    /// comes up empty, and only `trace_id` opens it. The person sees that it
    /// is yours and can go back to their own. While they use the panel, or
    /// after they changed or turned down one of yours, it is only offered to
    /// them: say what the list shows, too. With another page in front in your
    /// panel, Traces waits behind it as a tab. Not for an agent in a shell:
    /// the conversation has to come from the turn that makes the call.
    #[serde(default)]
    pub traces: Option<TracesFilter>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenOutput {
    /// Absent for a chat's own panel, which is no column of a tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub placement: Placement,
    /// The tab's columns, or the chat's own panels.
    pub screens: Vec<Option<String>>,
    /// The tab's column widths as stored, whether they came from `sizes` or
    /// from the ADE worker sharing them out; for a chat's own panels, each
    /// one's share of the tab.
    pub sizes: Vec<f64>,
    pub activated: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseInput {
    pub screen: String,
    /// With `screen: "chat"`, close only this conversation session panel.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The conversation whose own panel is closed: an agent in a shell passes
    /// `$III_SESSION_ID`. A call from a harness turn carries it by itself, and
    /// that wins. Other conversations keep theirs; without one, all are closed.
    #[serde(default)]
    pub conversation_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CloseOutput {
    /// Tabs the screen was detached from; empty when it was not mounted.
    pub tab_ids: Vec<String>,
    /// Whether a conversation's own panel was closed.
    pub chat_panel: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GetInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The stored layout document verbatim (`tabs`, `activeTabId`,
    /// `activatedAt`, `activatedBy`, …); `{}` when nothing was saved yet.
    pub value: Value,
    /// Where the document lives, for operators wondering what to delete.
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetInput {
    /// The whole layout document; replaces what is stored.
    pub value: Value,
    /// The `revision` of the document `value` was computed from. When the
    /// stored layout has moved past it, nothing is written and the call fails
    /// `WORKSPACE_CONFLICT`: re-read and apply the change again. Omitted, the
    /// write is unconditional.
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SetOutput {
    pub ok: bool,
}

/// The event `ade::workspace::on-changed` is called with: empty, a
/// doorbell. Re-read the layout with `ade::workspace::list`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {}

/// Ring `ade::workspace::on-changed` after each store write: browsers do
/// not poll the layout, they re-read it on the ring. The writer's own tab is
/// rung too: an injected page (learn-iii) calling `open` over the bus is the
/// tab that has to show the result.
fn register_changed(iii: &Arc<IIIClient>, store: &WorkspaceStore) {
    // Every observer is rung once as soon as it is active: a browser's first
    // read raced its observe, and an observer announced again after its
    // browser reattached missed whatever was written while it was away. The
    // ring is a call of the function for that observer alone, delivered like
    // every ring.
    let ring_iii = iii.clone();
    iii.on_observer_added_for(ON_CHANGED_FN, move |obs: Observer| {
        let iii = ring_iii.clone();
        async move {
            tokio::spawn(async move {
                if obs.accepted().await.is_err() {
                    return;
                }
                let request = for_observer::void_call(ON_CHANGED_FN, json!({}), obs.id());
                if let Err(error) = iii.call(request).await {
                    tracing::debug!(observer_id = obs.id(), %error, "workspace ring failed");
                }
            });
            Ok(())
        }
    });
    iii.on_observation_match_for(ON_CHANGED_FN, for_observer::every_call());
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(
                "Called after every change to the console workspace layout: open, close, or \
                 a browser's own edit. Each new observer also gets one call of its own as \
                 soon as it is active (metadata for_observer). The event is empty; re-read \
                 the layout with ade::workspace::list.",
            )
            .private(),
    );
    // Subscribed before the task starts, so no save slips between the two.
    let mut changed = store.subscribe();
    let iii = iii.clone();
    tokio::spawn(async move {
        while changed.changed().await.is_ok() {
            if iii.is_observed(ON_CHANGED_FN) {
                ring(&iii).await;
            }
            // ponytail: a fixed gap bounds a burst (the divider writes on every
            // keydown) to ~10 rings/s; the watch channel still rings once more
            // after the burst ends.
            tokio::time::sleep(RING_GAP).await;
        }
    });
}

async fn ring(iii: &IIIClient) {
    let request = CallRequest {
        function_id: ON_CHANGED_FN.to_string(),
        payload: json!({}),
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    if let Err(error) = iii.call(request).await {
        tracing::debug!(%error, "workspace ring failed");
    }
}

/// The conversation the call being handled came from, if any.
fn calling_chat(input: Option<&str>) -> Option<String> {
    let call = iii_sdk::current_invocation();
    let stamp = call
        .as_ref()
        .and_then(|call| call.metadata.as_ref()?.get(SESSION_STAMP)?.as_str());
    iii_calling_chat::calling_chat(Call {
        stamp,
        baggage: call.as_ref().and_then(|call| call.baggage.as_deref()),
        input,
    })
}

/// The conversation whose own panel this open makes. `None`: a column every
/// one shows, which a caller that asked for `belongs_to: "chat"` never gets
/// by surprise.
async fn chat_to_open_for(
    iii: &IIIClient,
    store: &WorkspaceStore,
    input: &OpenInput,
) -> Result<Option<String>, Error> {
    let layout = load_layout(store).await?.value;
    check_shared_screen(input.screen.trim(), input.belongs_to)?;
    if !chat_panels::is_chat_page(input.screen.trim(), input.belongs_to, &layout) {
        return Ok(None);
    }
    let new_tab = input.placement == Some(PlacementRequest::NewTab);
    let follows = !new_tab && chat_panels::follow_chat(iii).await;
    check_chat_wish(input.belongs_to, new_tab, follows)?;
    if !follows {
        return Ok(None);
    }
    // The panel is the caller's own, a sub-agent's too. The console draws it
    // beside the chat the sub-agent is part of as well.
    known_chat(
        calling_chat(input.conversation_id.as_deref()),
        input.belongs_to,
    )
}

/// The conversation whose own Traces gets the filter in `input`. `turn` is the
/// one the harness made the call for; the `conversation_id` input doesn't
/// count here. Never the Traces every conversation shows: that one's filter is
/// the person's.
fn chat_to_filter_for(input: &OpenInput, turn: Option<String>) -> Result<String, Error> {
    if input.screen.trim() != TRACES_SCREEN {
        return Err(remote(
            CODE_INVALID_SCREEN,
            "`traces` is a filter for `screen: \"traces\"`",
        ));
    }
    if input.belongs_to == Some(BelongsTo::Workspace)
        || input.placement == Some(PlacementRequest::NewTab)
    {
        return Err(remote(
            CODE_INVALID_PLACEMENT,
            "`traces` opens the conversation's own panel; leave out `placement` and \
             `belongs_to`. The Traces every conversation shows keeps the person's filter.",
        ));
    }
    let named = input.conversation_id.as_deref().map(str::trim);
    match turn {
        Some(turn) if named.is_none_or(|id| id.is_empty() || id == turn) => Ok(turn),
        Some(_) => Err(remote(
            CODE_NO_CHAT,
            "`traces` filters the calling conversation's own panel, and `conversation_id` names \
             another one. Leave it out.",
        )),
        None => Err(remote(
            CODE_NO_CHAT,
            "`traces` needs a call from a conversation's own turn, and this one is from outside \
             (a shell, say). Open Traces without it and tell the person what to look for.",
        )),
    }
}

/// Refuse an explicit `belongs_to: "chat"` for a screen of the console's own.
fn check_shared_screen(screen: &str, asked: Option<BelongsTo>) -> Result<(), Error> {
    if asked != Some(BelongsTo::Chat) || screen.starts_with(EXT_SCREEN_PREFIX) {
        return Ok(());
    }
    Err(remote(
        CODE_INVALID_PLACEMENT,
        format!(
            "`belongs_to: \"chat\"` is for a worker's page (`ext:<page-id>`): `{screen}` is \
             always every conversation's. Leave `belongs_to` out."
        ),
    ))
}

/// Refuse an explicit `belongs_to: "chat"` that something else rules out.
fn check_chat_wish(asked: Option<BelongsTo>, new_tab: bool, follows: bool) -> Result<(), Error> {
    if asked != Some(BelongsTo::Chat) || follows {
        return Ok(());
    }
    let message = if new_tab {
        "`belongs_to: \"chat\"` and `placement: \"new-tab\"` exclude each other: a \
         conversation's own panel is in no tab. Leave out `placement` to open it beside the \
         conversation, or `belongs_to` for a new tab every conversation shows."
    } else {
        "`belongs_to: \"chat\"` is not possible while conversations share their panels: \
         `tabs.follow_chat` is off in the `console` configuration. Leave `belongs_to` out to \
         show the page in every conversation."
    };
    Err(remote(CODE_INVALID_PLACEMENT, message))
}

fn known_chat(chat: Option<String>, asked: Option<BelongsTo>) -> Result<Option<String>, Error> {
    if chat.is_none() && asked == Some(BelongsTo::Chat) {
        return Err(remote(
            CODE_NO_CHAT,
            "`belongs_to: \"chat\"` needs a conversation, and none is known for this call. \
             Pass its session id as `conversation_id` (in an agent's \
             shell: $III_SESSION_ID), or leave `belongs_to` out to show the page in every \
             conversation.",
        ));
    }
    Ok(chat)
}

/// The share of the tab `sizes` gives a chat's own panel. `placed` is where the
/// page would be as a column of a tab: a caller that sends one width per
/// column of that tab, as `list` tells it to, gets the width it meant for the
/// page. The widths of the chat and the panel alone do as well.
fn panel_size(
    sizes: Option<&[f64]>,
    direction: Direction,
    placed: &Opened,
) -> Result<Option<f64>, Error> {
    let Some(sizes) = sizes else { return Ok(None) };
    let columns = placed.screens.len();
    let (count, at) = if sizes.len() == columns {
        (columns, placed.column)
    } else if sizes.len() == 2 {
        (2, usize::from(direction == Direction::Right))
    } else {
        return Err(remote(
            CODE_INVALID_SIZES,
            format!(
                "`sizes` must carry {columns} widths, one per column of the tab with this page \
                 in it, or two, the conversation's and its panel's, in screen order: got {}",
                sizes.len()
            ),
        ));
    };
    let share = validated_sizes(sizes, count)?[at];
    // Rounded up to the whole tab, it would be read back as no width at all.
    if share >= 1.0 {
        return Err(remote(
            CODE_INVALID_SIZES,
            "the entries of `sizes` are too far apart to normalize",
        ));
    }
    Ok(Some(share))
}

/// Open `screen` as `chat`'s own panel. `None` when every chat already shares
/// it: then it is reused where it is.
async fn open_for_chat(
    store: &WorkspaceStore,
    chat: &str,
    screen: &str,
    relative_to: &str,
    input: &OpenInput,
) -> Result<Option<OpenOutput>, Error> {
    let _guard = store.lock().await;
    let mut layout = load_layout(store).await?;
    let own = chat_panels::has(&layout.value, chat, screen);
    // A filter never goes to the Traces every conversation shows.
    if !own && input.traces.is_none() && layout.tabs.iter().any(|tab| tab.has_screen(screen)) {
        return Ok(None);
    }
    let direction = input.direction.unwrap_or_default();
    let placed = open_screen(
        &layout.tabs,
        &layout.active_tab_id,
        screen,
        relative_to,
        direction,
        new_tab_id,
        new_pane_id,
    );
    let size = panel_size(input.sizes.as_deref(), direction, &placed)?;
    let before = chat_panels::snapshot(&layout.value, chat);
    chat_panels::open(
        &mut layout.value,
        chat,
        screen,
        direction,
        size,
        new_pane_id,
        now_ms(),
    );
    if let Some(filter) = &input.traces {
        chat_panels::ask(&mut layout.value, chat, &before, new_pane_id(), filter);
    }
    let panels = chat_panels::list(&layout.value, chat);
    let (tabs, active_tab_id) = (layout.tabs.clone(), layout.active_tab_id.clone());
    layout.store(store, &tabs, &active_tab_id, false).await?;
    Ok(Some(OpenOutput {
        tab_id: None,
        column: None,
        placement: Placement::ChatPanel,
        screens: panels.iter().map(|p| Some(p.screen.clone())).collect(),
        sizes: panels.iter().map(|p| p.size).collect(),
        activated: false,
    }))
}

async fn open(
    store: &WorkspaceStore,
    chat: Option<&str>,
    input: OpenInput,
) -> Result<OpenOutput, Error> {
    let screen = validated_screen_target(&input.screen, input.session_id.as_deref())?;
    let relative_to = match input.relative_to.as_deref() {
        Some(raw) => validated_screen(raw.trim())?,
        None => CHAT_SCREEN.to_string(),
    };
    let direction = input.direction.unwrap_or_default();
    let activate = input.activate.unwrap_or(true);
    if let Some(chat) = chat
        && let Some(opened) = open_for_chat(store, chat, &screen, &relative_to, &input).await?
    {
        return Ok(opened);
    }
    let _guard = store.lock().await;
    let layout = load_layout(store).await?;
    let opened = match input.placement.unwrap_or_default() {
        PlacementRequest::NewTab => open_in_new_tab(&layout.tabs, &screen, new_tab_id),
        PlacementRequest::Auto => open_screen(
            &layout.tabs,
            &layout.active_tab_id,
            &screen,
            &relative_to,
            direction,
            new_tab_id,
            new_pane_id,
        ),
    };
    let active_tab_id = if activate {
        opened.tab_id.clone()
    } else {
        layout.active_tab_id.clone()
    };
    // Placement and widths land in ONE store. A caller that opened
    // first and resized second would leave a gap, and the browser
    // writes this same entry on every divider drag.
    let mut tabs = opened.tabs.clone().unwrap_or_else(|| layout.tabs.clone());
    let resized = match input.sizes.as_deref() {
        Some(requested) => {
            let tab = tabs
                .iter_mut()
                .find(|t| t.id == opened.tab_id)
                .ok_or_else(|| remote(CODE_INVALID_SIZES, "the opened tab is gone"))?;
            let columns = tab.column_count();
            let sizes = validated_sizes(requested, columns)?;
            *tab = tab.with_layout(tab.normalized_screens(columns), Some(sizes), None);
            true
        }
        None => false,
    };
    // An activating open always writes: the stamp is what makes a browser
    // showing another tab switch to this one, pointer moved or not.
    if opened.tabs.is_some() || resized || activate {
        layout.store(store, &tabs, &active_tab_id, activate).await?;
    }
    let sizes = tabs
        .iter()
        .find(|t| t.id == opened.tab_id)
        .map(|t| t.normalized_sizes(t.column_count()))
        .unwrap_or_default();
    Ok(OpenOutput {
        tab_id: Some(opened.tab_id),
        column: Some(opened.column),
        placement: opened.placement,
        screens: opened.screens,
        sizes,
        activated: activate,
    })
}

async fn set(store: &WorkspaceStore, input: SetInput) -> Result<SetOutput, Error> {
    if !input.value.is_object() {
        return Err(remote(
            CODE_INVALID_LAYOUT,
            "`value` must be the layout document (a JSON object)",
        ));
    }
    let _guard = store.lock().await;
    if let Some(expected) = input.expected_revision {
        let stored = store
            .load()
            .await
            .map_err(|e| remote(CODE_UNAVAILABLE, e))?
            .as_ref()
            .map_or(0, workspace_store::revision);
        if stored != expected {
            return Err(remote(
                CODE_CONFLICT,
                format!(
                    "the layout moved to revision {stored} after revision {expected} was read; \
                     re-read it and apply the change again"
                ),
            ));
        }
    }
    store
        .save(&input.value)
        .await
        .map_err(|e| remote(CODE_UNAVAILABLE, e))?;
    Ok(SetOutput { ok: true })
}

pub fn register(iii: &Arc<IIIClient>, store: Arc<WorkspaceStore>) {
    register_changed(iii, &store);
    let workspace = store.clone();
    iii.register_function(
        "ade::workspace::get",
        RegisterFunction::new_async(move |_: GetInput| {
            let store = workspace.clone();
            async move {
                let value = store
                    .load()
                    .await
                    .map_err(|e| remote(CODE_UNAVAILABLE, e))?
                    .unwrap_or_else(|| json!({}));
                Ok::<_, Error>(GetOutput {
                    value,
                    path: store.path().await.display().to_string(),
                })
            }
        })
        .description(
            "Internal: read the raw console workspace layout document the SPA renders \
             (`<data_dir>/workspace.json`). Agents use `ade::workspace::list`.",
        )
        .metadata(json!({ "internal": true })),
    );

    let workspace = store.clone();
    iii.register_function(
        "ade::workspace::set",
        RegisterFunction::new_async(move |input: SetInput| {
            let store = workspace.clone();
            async move { set(&store, input).await }
        })
        .description(
            "Internal: replace the raw console workspace layout document wholesale \
             (the SPA's read-modify-write path; `expected_revision` refuses a stale \
             copy with WORKSPACE_CONFLICT). Agents use `ade::workspace::open` \
             and `close`.",
        )
        .metadata(json!({ "internal": true })),
    );

    let workspace = store.clone();
    let client = iii.clone();
    iii.register_function(
        "ade::workspace::list",
        RegisterFunction::new_async(move |input: ListInput| {
            let store = workspace.clone();
            let iii = client.clone();
            async move {
                let chat = match calling_chat(input.conversation_id.as_deref()) {
                    // The caller's own panels, shown beside it only.
                    Some(chat) if chat_panels::follow_chat(&iii).await => Some(chat),
                    _ => None,
                };
                let layout = load_layout(&store).await?;
                let tabs = layout
                    .tabs
                    .iter()
                    .map(|t| TabSummary {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        columns: t.column_count(),
                        screens: t.normalized_screens(t.column_count()),
                        sizes: t.normalized_sizes(t.column_count()),
                        active: t.id == layout.active_tab_id,
                    })
                    .collect();
                Ok::<_, Error>(ListOutput {
                    tabs,
                    chat_panels: chat
                        .map(|chat| chat_panels::list(&layout.value, &chat))
                        .unwrap_or_default(),
                    active_tab_id: layout.active_tab_id,
                })
            }
        })
        .description(
            "List the console workspace the human sees: every tab with its columns, \
             screens and column widths, plus which tab is active. Screens are `chat`, \
             `chat:<session-id>`, `traces`, `workers`, or `ext:<page>` for worker pages. \
             `chat_panels` are the calling chat's own. \
             Read this before passing `sizes` to `open`, so the widths you send are \
             relative to the layout that is actually up.",
        ),
    );

    let workspace = store.clone();
    let client = iii.clone();
    iii.register_function(
        "ade::workspace::open",
        RegisterFunction::new_async(move |input: OpenInput| {
            let store = workspace.clone();
            let iii = client.clone();
            async move {
                let mut input = input;
                let chat = match input.traces.take() {
                    None => chat_to_open_for(&iii, &store, &input).await?,
                    Some(filter) => {
                        input.traces = Some(
                            filter
                                .checked()
                                .map_err(|why| remote(CODE_INVALID_FILTER, why))?,
                        );
                        let chat = chat_to_filter_for(&input, calling_chat(None))?;
                        if !chat_panels::follow_chat(&iii).await {
                            return Err(remote(
                                CODE_INVALID_PLACEMENT,
                                "`traces` needs a panel of the conversation's own, and \
                                 conversations share their panels: `tabs.follow_chat` is off in \
                                 the `console` configuration. Open Traces without it and tell \
                                 the person what to look for.",
                            ));
                        }
                        Some(chat)
                    }
                };
                open(&store, chat.as_deref(), input).await
            }
        })
        .description(
            "Show a screen in the console workspace next to the conversation (reusing the tab \
             that already shows it) and switch every open console to that tab. Screens: \
             `ext:ide` (files), `ext:browser`, `ext:editor`, `workers`, or \
             `{\"screen\":\"chat\",\"session_id\":\"<id>\"}` for a pinned chat. It lands \
             right of the chat panel unless `relative_to` names another screen, which is \
             found in whichever tab shows it; `direction` picks the side (`right` or `left`). \
             The browser, the IDE and other pages that belong to a conversation open as \
             yours alone, seen beside it (a \
             sub-agent's beside the conversation it is part of, too); from a shell, pass `conversation_id: $III_SESSION_ID` for that. \
             When the person wants to look for themselves at a part of what you did (the \
             messages in which something failed or a function was called, everything since a \
             certain time), open Traces once with a `traces` filter instead of opening traces one \
             by one or writing a list, and say what to look for; a question is answered in your \
             reply. Not from a shell. It opens as your conversation's own, lists what your \
             conversation did and says that the filter is yours; while the person uses it, the \
             filter is only offered.",
        ),
    );

    let workspace = store;
    iii.register_function(
        "ade::workspace::close",
        RegisterFunction::new_async(move |input: CloseInput| {
            let store = workspace.clone();
            async move {
                let screen = validated_screen_target(&input.screen, input.session_id.as_deref())?;
                // The caller's own panel; a call from no chat closes it in all.
                let chat = calling_chat(input.conversation_id.as_deref());
                let _guard = store.lock().await;
                let mut layout = load_layout(&store).await?;
                let chat_panel = match &chat {
                    Some(chat) => chat_panels::close(&mut layout.value, chat, &screen, now_ms()),
                    None => chat_panels::close_everywhere(&mut layout.value, &screen, now_ms()),
                };
                let (tabs, tab_ids) = close_screen(&layout.tabs, &screen);
                if chat_panel || !tab_ids.is_empty() {
                    let active_tab_id = layout.active_tab_id.clone();
                    layout.store(&store, &tabs, &active_tab_id, false).await?;
                }
                Ok::<_, Error>(CloseOutput {
                    tab_ids,
                    chat_panel,
                })
            }
        })
        .description(
            "Remove a screen from the console workspace wherever it is shown, and your \
             conversation's own panel of it; other conversations keep theirs (a call \
             from no conversation closes it in all of them). Pass `screen: chat` with \
             `session_id` to close one pinned conversation panel. Idempotent: an \
             unmounted screen returns an empty `tab_ids`.",
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = include_str!("../../web/src/lib/workspace-open.fixtures.json");

    fn fixed_id() -> String {
        "tab-new".to_string()
    }

    fn fixed_pane_id() -> String {
        "pane-new".to_string()
    }

    fn tabs_from(value: &Value) -> Vec<Tab> {
        serde_json::from_value(value.clone()).unwrap()
    }

    #[test]
    fn screen_validation() {
        for ok in [
            "chat",
            "chat:child",
            "chat:child:attempt:2",
            "traces",
            "workers",
            "ext:ide",
            "ext:browser",
        ] {
            assert!(is_valid_screen(ok), "{ok}");
        }
        for bad in ["", "chat:", "ext:", "configuration", "settings", "http://x"] {
            assert!(!is_valid_screen(bad), "{bad}");
        }
        assert_eq!(
            session_id_for_chat_screen("chat:child:attempt:2"),
            Some("child:attempt:2")
        );
        assert_eq!(session_id_for_chat_screen("chat"), None);
    }

    #[test]
    fn sizes_are_normalized_and_checked_against_the_column_count() {
        assert_eq!(
            validated_sizes(&[3.0, 4.0, 3.0], 3).unwrap(),
            vec![0.3, 0.4, 0.3]
        );
        assert_eq!(
            validated_sizes(&[0.3, 0.4, 0.3], 3).unwrap(),
            vec![0.3, 0.4, 0.3]
        );
        for bad in [vec![0.5, 0.5], vec![0.3, 0.4, 0.3, 0.1]] {
            assert!(validated_sizes(&bad, 3).is_err(), "{bad:?}");
        }
        for bad in [
            vec![0.5, 0.0, 0.5],
            vec![0.5, -0.1, 0.6],
            vec![0.5, f64::NAN, 0.5],
            // Finite on their own, infinite once summed.
            vec![f64::MAX, f64::MAX, f64::MAX],
        ] {
            assert!(validated_sizes(&bad, 3).is_err(), "{bad:?}");
        }
        // Finite sum, but the small entry divides down to zero — which
        // `is_valid_tab` rejects, so the write must not get that far.
        for bad in [
            vec![f64::MAX, f64::MIN_POSITIVE],
            vec![f64::MIN_POSITIVE, f64::MAX],
        ] {
            assert!(validated_sizes(&bad, 2).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn structured_chat_target_validation() {
        assert_eq!(
            validated_screen_target("chat", Some("child:attempt:2")).unwrap(),
            "chat:child:attempt:2"
        );
        assert_eq!(
            validated_screen_target("chat:child", None).unwrap(),
            "chat:child"
        );
        assert!(validated_screen_target("chat", Some("")).is_err());
        assert!(validated_screen_target("chat", Some("   ")).is_err());
        assert!(validated_screen_target("workers", Some("child")).is_err());
    }

    #[test]
    fn open_matches_the_spa_fixtures() {
        let fixtures: Value = serde_json::from_str(FIXTURES).unwrap();
        for case in fixtures["open"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let tabs = tabs_from(&case["tabs"]);
            let active = case["activeTabId"].as_str().unwrap();
            let opened = open_screen(
                &tabs,
                active,
                case["screen"].as_str().unwrap(),
                case["relativeTo"].as_str().unwrap_or(CHAT_SCREEN),
                serde_json::from_value(case["direction"].clone()).unwrap_or_default(),
                fixed_id,
                fixed_pane_id,
            );
            let next = opened.tabs.clone().unwrap_or_else(|| tabs.clone());
            assert_eq!(json!(next), case["expect"]["tabs"], "tabs: {name}");
            assert_eq!(
                json!(opened.tab_id),
                case["expect"]["activeTabId"],
                "active: {name}"
            );
            let tab = next.iter().find(|t| t.id == opened.tab_id).unwrap();
            assert_eq!(
                tab.screens.get(opened.column).cloned().flatten().as_deref(),
                case["screen"].as_str(),
                "column: {name}"
            );
        }
    }

    #[test]
    fn close_matches_the_spa_fixtures() {
        let fixtures: Value = serde_json::from_str(FIXTURES).unwrap();
        for case in fixtures["close"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let tabs = tabs_from(&case["tabs"]);
            let (next, touched) = close_screen(&tabs, case["screen"].as_str().unwrap());
            assert_eq!(json!(next), case["expect"]["tabs"], "tabs: {name}");
            assert_eq!(json!(touched), case["expect"]["tabIds"], "ids: {name}");
        }
    }

    #[test]
    fn existing_screen_leaves_the_layout_untouched() {
        let tabs = tabs_from(&json!([
            { "id": "a", "columns": 2, "screens": ["chat", "ext:ide"] }
        ]));
        let opened = open_screen(
            &tabs,
            "a",
            "ext:ide",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert_eq!(opened.placement, Placement::Existing);
        assert!(opened.tabs.is_none());
        assert_eq!(opened.column, 1);
    }

    #[test]
    fn structural_edits_keep_pane_ids_aligned() {
        let tabs = tabs_from(&json!([
            {
                "id": "a",
                "columns": 2,
                "screens": ["chat", "traces"],
                "paneIds": ["pane-chat", "pane-traces"]
            }
        ]));
        let opened = open_screen(
            &tabs,
            "a",
            "ext:ide",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        let opened_tabs = opened.tabs.unwrap();
        assert_eq!(
            opened_tabs[0].rest.get("paneIds"),
            Some(&json!(["pane-chat", "pane-new", "pane-traces"]))
        );

        let (closed, touched) = close_screen(&opened_tabs, "ext:ide");
        assert_eq!(touched, vec!["a"]);
        assert_eq!(
            closed[0].rest.get("paneIds"),
            Some(&json!(["pane-chat", "pane-traces"]))
        );
    }

    #[test]
    fn full_tab_opens_a_fresh_chat_plus_screen_tab() {
        let screens: Vec<Option<String>> = (0..MAX_COLUMNS)
            .map(|i| {
                Some(if i == 0 {
                    CHAT_SCREEN.to_string()
                } else {
                    format!("ext:p{i}")
                })
            })
            .collect();
        let full = Tab {
            id: "a".to_string(),
            name: None,
            columns: Some(MAX_COLUMNS as u64),
            screens,
            sizes: None,
            rest: Map::new(),
        };
        let opened = open_screen(
            &[full],
            "a",
            "ext:ide",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert_eq!(opened.placement, Placement::NewTab);
        assert_eq!(opened.tab_id, "tab-new");
        let next = opened.tabs.unwrap();
        assert_eq!(next.len(), 2);
        assert_eq!(
            next[1].screens,
            vec![Some("chat".to_string()), Some("ext:ide".to_string())]
        );
    }

    #[test]
    fn full_tab_opens_a_session_specific_chat_without_a_generic_chat() {
        let screens = (0..MAX_COLUMNS)
            .map(|i| Some(format!("ext:p{i}")))
            .collect();
        let full = Tab {
            id: "a".to_string(),
            name: None,
            columns: Some(MAX_COLUMNS as u64),
            screens,
            sizes: None,
            rest: Map::new(),
        };
        let opened = open_screen(
            &[full],
            "a",
            "chat:child",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert_eq!(opened.placement, Placement::NewTab);
        assert_eq!(opened.column, 0);
        let next = opened.tabs.unwrap();
        assert_eq!(next[1].columns, Some(1));
        assert_eq!(next[1].screens, vec![Some("chat:child".to_string())]);
    }

    #[test]
    fn parse_migrates_and_filters_like_the_spa() {
        let value = json!({
            "activeTabId": "t1",
            "tabs": [
                { "id": "t1", "columns": 2, "screens": ["chat", "configuration"], "extra": 1 },
                { "id": "t2", "screens": ["browser", "worktrees"] },
                { "id": "", "screens": ["chat"] },
                { "id": "t4", "screens": ["chat", "bogus"] }
            ]
        });
        let tabs = parse_tabs(&value);
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].screens, vec![Some("chat".to_string()), None]);
        assert_eq!(tabs[0].rest.get("extra"), Some(&json!(1)));
        assert_eq!(
            tabs[1].screens,
            vec![
                Some("ext:browser".to_string()),
                Some("ext:worktree".to_string())
            ]
        );
        assert_eq!(parse_active_tab_id(&value).as_deref(), Some("t1"));
    }

    #[test]
    fn a_stored_triggers_screen_reads_as_the_observers_page() {
        let value = json!({
            "activeTabId": "t1",
            "tabs": [{ "id": "t1", "columns": 2, "screens": ["chat", "ext:triggers"] }]
        });
        let tabs = parse_tabs(&value);
        assert_eq!(
            tabs[0].screens,
            vec![Some("chat".to_string()), Some("ext:observers".to_string())]
        );
        assert!(tabs[0].has_screen("ext:observers"));

        // Opening the Observers page finds the stored column instead of
        // placing a second one.
        let opened = open_screen(
            &tabs,
            "t1",
            "ext:observers",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert!(opened.tabs.is_none(), "the page is already mounted");

        // Closing it removes the stored column.
        let (closed, _) = close_screen(&tabs, "ext:observers");
        let merged = merge_tabs(&raw_tabs(&value), &closed);
        assert_eq!(merged[0]["screens"], json!(["chat"]));
    }

    #[test]
    fn merge_keeps_unparsed_and_untouched_entries_verbatim() {
        let raw = vec![
            json!({ "id": "a", "columns": 2, "screens": ["chat", null], "pinned": true }),
            json!({ "id": "weird", "screens": ["from-the-future"], "x": 1 }),
            json!({ "id": "c", "screens": ["chat", "traces"] }),
        ];
        let tabs: Vec<Tab> = raw.iter().filter_map(parse_tab).collect();
        assert_eq!(tabs.len(), 2);
        let opened = open_screen(
            &tabs,
            "a",
            "ext:ide",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        let merged = merge_tabs(&raw, &opened.tabs.unwrap());
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0]["screens"], json!(["chat", "ext:ide"]));
        assert_eq!(merged[0]["pinned"], json!(true));
        assert_eq!(merged[1], raw[1]);
        assert_eq!(merged[2], raw[2]);

        let appended = merge_tabs(
            &raw,
            &open_screen(
                &tabs,
                "c",
                "workers",
                CHAT_SCREEN,
                Direction::Right,
                fixed_id,
                fixed_pane_id,
            )
            .tabs
            .unwrap(),
        );
        assert_eq!(appended.len(), 3);
        assert_eq!(appended[2]["screens"], json!(["chat", "workers", "traces"]));
        let brand_new = merge_tabs(&[], &default_tabs());
        assert_eq!(brand_new[0]["id"], json!("tab-home"));
    }

    #[test]
    fn a_new_tab_is_forced_even_when_the_screen_is_already_mounted() {
        let tabs = tabs_from(&json!([
            { "id": "a", "columns": 2, "screens": ["chat", "traces"] }
        ]));
        // `open_screen` would hand back the tab that already shows it.
        assert_eq!(
            open_screen(
                &tabs,
                "a",
                "traces",
                CHAT_SCREEN,
                Direction::Right,
                fixed_id,
                fixed_pane_id
            )
            .placement,
            Placement::Existing
        );
        let opened = open_in_new_tab(&tabs, "traces", fixed_id);
        assert_eq!(opened.placement, Placement::NewTab);
        assert_ne!(opened.tab_id, "a");
        // Chat rides along, and the caller is told which column it landed in.
        assert_eq!(
            opened.screens,
            vec![Some("chat".into()), Some("traces".into())]
        );
        assert_eq!(opened.column, 1);
        // The tab it was already on is left alone.
        let next = opened.tabs.unwrap();
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].screens, tabs[0].screens);
    }

    #[test]
    fn empty_layouts_never_panic() {
        assert!(resolve_active(&[], Some("x")).is_none());
        let opened = open_screen(
            &[],
            "x",
            "workers",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert_eq!(opened.placement, Placement::NewTab);
        assert_eq!(opened.tabs.unwrap().len(), 1);
        let stale = open_screen(
            &default_tabs(),
            "missing",
            "workers",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        assert_eq!(stale.tab_id, "tab-home");
    }

    #[test]
    fn with_layout_keeps_sibling_keys() {
        let value = json!({ "tabs": [], "other": true });
        let next = with_layout(value, &merge_tabs(&[], &default_tabs()), "tab-home", false);
        assert_eq!(next.pointer("/other"), Some(&json!(true)));
        assert_eq!(next.pointer("/activeTabId"), Some(&json!("tab-home")));
        assert_eq!(
            next.pointer("/tabs/0/screens"),
            Some(&json!(["chat", "traces"]))
        );
        // The document is flat: no legacy `workspace` envelope is ever written.
        assert!(next.get("workspace").is_none());
    }

    #[test]
    fn a_moved_pointer_is_stamped_as_a_function_activation() {
        let value = json!({ "activeTabId": "tab-a", "activatedAt": 5, "activatedBy": "browser" });
        let next = with_layout_at(value, &[], "tab-b", true, 99);
        assert_eq!(next["activeTabId"], "tab-b");
        assert_eq!(next["activatedAt"], 99);
        assert_eq!(next["activatedBy"], "function");
    }

    #[test]
    fn an_unchanged_pointer_keeps_the_previous_activation() {
        let value = json!({ "activeTabId": "tab-a", "activatedAt": 5, "activatedBy": "browser" });
        let next = with_layout_at(value, &[], "tab-a", false, 99);
        assert_eq!(next["activeTabId"], "tab-a");
        assert_eq!(next["activatedAt"], 5);
        assert_eq!(next["activatedBy"], "browser");
    }

    #[test]
    fn a_housekeeping_write_over_a_missing_pointer_is_not_an_activation() {
        let next = with_layout_at(json!({}), &[], "tab-home", false, 7);
        assert_eq!(next["activeTabId"], "tab-home");
        assert!(next.get("activatedBy").is_none());
        assert!(next.get("activatedAt").is_none());
    }

    #[test]
    fn a_stale_raw_pointer_is_not_restamped_by_a_close() {
        let value = json!({ "activeTabId": "gone", "activatedAt": 5, "activatedBy": "browser" });
        let next = with_layout_at(value, &[], "tab-home", false, 99);
        assert_eq!(next["activeTabId"], "gone");
        assert_eq!(next["activatedBy"], "browser");
    }

    fn scratch_store(tag: &str) -> WorkspaceStore {
        WorkspaceStore::new(std::env::temp_dir().join(format!(
            "ade-workspace-fns-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        )))
    }

    #[tokio::test]
    async fn load_layout_starts_from_defaults_and_store_round_trips_through_the_file() {
        let store = scratch_store("roundtrip");
        let layout = load_layout(&store).await.unwrap();
        assert_eq!(layout.tabs, default_tabs());
        assert_eq!(layout.active_tab_id, "tab-home");
        assert!(layout.raw.is_empty());

        let opened = open_screen(
            &layout.tabs,
            &layout.active_tab_id,
            "ext:ide",
            CHAT_SCREEN,
            Direction::Right,
            fixed_id,
            fixed_pane_id,
        );
        let tabs = opened.tabs.unwrap();
        layout
            .store(&store, &tabs, "tab-home", false)
            .await
            .unwrap();

        let reloaded = load_layout(&store).await.unwrap();
        assert_eq!(reloaded.tabs, tabs);
        assert_eq!(reloaded.active_tab_id, "tab-home");
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["activeTabId"], "tab-home");
        assert_eq!(
            doc["tabs"][0]["screens"],
            json!(["chat", "ext:ide", "traces"])
        );
        assert!(doc.get("workspace").is_none());
        let _ = std::fs::remove_dir_all(store.dir().await);
    }

    #[test]
    fn the_changed_event_is_an_empty_object() {
        assert_eq!(serde_json::to_value(ChangedEvent {}).unwrap(), json!({}));
        assert!(serde_json::from_value::<ChangedEvent>(json!({})).is_ok());
    }

    #[tokio::test]
    async fn an_activating_open_always_stamps_so_every_browser_follows() {
        let store = scratch_store("stamp");
        // Another browser clicked tab b last; this one shows tab a.
        store
            .save(&json!({
                "tabs": [
                    { "id": "a", "columns": 2, "screens": ["chat", "ext:learn-iii"] },
                    { "id": "b", "columns": 2, "screens": ["chat", "traces"] }
                ],
                "activeTabId": "b",
                "activatedAt": 1,
                "activatedBy": "browser"
            }))
            .await
            .unwrap();
        let input = |value: Value| serde_json::from_value::<OpenInput>(value).unwrap();

        // Already mounted in the active tab: nothing moves, yet the stamp lands.
        let out = open(&store, None, input(json!({ "screen": "traces" })))
            .await
            .unwrap();
        assert_eq!(out.tab_id.as_deref(), Some("b"));
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["activeTabId"], "b");
        assert_eq!(doc["activatedBy"], "function");
        assert!(doc["activatedAt"].as_i64().unwrap() > 1);

        // A named anchor wins over the active pointer: the tab showing it.
        let out = open(
            &store,
            None,
            input(json!({ "screen": "workers", "relative_to": "ext:learn-iii" })),
        )
        .await
        .unwrap();
        assert_eq!(out.tab_id.as_deref(), Some("a"));
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["activeTabId"], "a");
        assert_eq!(
            doc["tabs"][0]["screens"],
            json!(["chat", "ext:learn-iii", "workers"])
        );

        // `activate: false` on a mounted screen writes nothing.
        let before = store.load().await.unwrap();
        open(
            &store,
            None,
            input(json!({ "screen": "traces", "activate": false })),
        )
        .await
        .unwrap();
        assert_eq!(store.load().await.unwrap(), before);
        let _ = std::fs::remove_dir_all(store.dir().await);
    }

    #[test]
    fn an_explicit_wish_for_a_chat_is_refused_where_it_cannot_be_met() {
        let chat = Some(BelongsTo::Chat);
        let refused = |new_tab, follows| {
            let error = check_chat_wish(chat, new_tab, follows).unwrap_err();
            matches!(&error, Error::Remote { code, .. } if code == CODE_INVALID_PLACEMENT)
        };
        assert!(refused(true, false));
        assert!(refused(false, false));
        assert!(check_chat_wish(chat, false, true).is_ok());
        for screen in ["traces", "workers", "chat", "chat:s_1"] {
            let error = check_shared_screen(screen, chat).unwrap_err();
            assert!(
                matches!(&error, Error::Remote { code, .. } if code == CODE_INVALID_PLACEMENT),
                "{screen}"
            );
            assert!(check_shared_screen(screen, None).is_ok());
            assert!(check_shared_screen(screen, Some(BelongsTo::Workspace)).is_ok());
        }
        assert!(check_shared_screen("ext:kanban", chat).is_ok());
        // Nobody asked: a new tab, or the switch, wins as it always did.
        assert!(check_chat_wish(None, true, false).is_ok());
        assert!(check_chat_wish(Some(BelongsTo::Workspace), true, false).is_ok());
    }

    /// The width a page opened with `sizes` gets as chat `c1`'s own panel.
    async fn panel_width(screens: Value, input: Value) -> Result<f64, Error> {
        let columns = screens.as_array().unwrap().len();
        let store = scratch_store("panel-width");
        let tab = json!({ "id": "a", "columns": columns, "screens": screens });
        store
            .save(&json!({ "tabs": [tab], "activeTabId": "a" }))
            .await
            .unwrap();
        let input = serde_json::from_value::<OpenInput>(input).unwrap();
        let opened = open(&store, Some("c1"), input).await;
        let _ = std::fs::remove_dir_all(store.dir().await);
        opened.map(|out| out.sizes[0])
    }

    #[tokio::test]
    async fn a_panel_takes_the_widths_that_counted_it_as_a_column() {
        let browser = |sizes: Value| json!({ "screen": "ext:browser", "sizes": sizes });
        // It would have filled the empty column, whose width is meant.
        let empty = json!(["chat", "traces", null]);
        let filled = panel_width(empty.clone(), browser(json!([1, 1, 2])));
        assert_eq!(filled.await.unwrap(), 0.5);
        // It would have been a new one, right of the chat.
        let full = json!(["chat", "traces"]);
        let added = panel_width(full.clone(), browser(json!([1, 2, 1])));
        assert_eq!(added.await.unwrap(), 0.5);
        // Left of the chat, and beside another screen.
        let left = json!({ "screen": "ext:browser", "sizes": [2, 1, 1], "direction": "left" });
        assert_eq!(panel_width(full.clone(), left).await.unwrap(), 0.5);
        let beside =
            json!({ "screen": "ext:browser", "sizes": [1, 1, 2], "relative_to": "traces" });
        assert_eq!(panel_width(full, beside).await.unwrap(), 0.5);
        // The chat's and the panel's alone.
        let two = panel_width(empty.clone(), browser(json!([1, 3])));
        assert_eq!(two.await.unwrap(), 0.75);

        let Err(Error::Remote { code, message, .. }) =
            panel_width(empty, browser(json!([1, 1, 1, 1]))).await
        else {
            panic!("four widths fit neither count");
        };
        assert_eq!(code, CODE_INVALID_SIZES);
        assert!(message.contains("must carry 3 widths"), "{message}");
    }

    #[test]
    fn an_explicit_wish_for_a_chat_is_refused_without_one() {
        assert_eq!(known_chat(None, None).unwrap(), None);
        let refused = known_chat(None, Some(BelongsTo::Chat)).unwrap_err();
        assert!(matches!(&refused, Error::Remote { code, .. } if code == CODE_NO_CHAT));
        let chat = known_chat(Some("c1".to_string()), Some(BelongsTo::Chat));
        assert_eq!(chat.unwrap().as_deref(), Some("c1"));
    }

    async fn doc_columns(store: &WorkspaceStore) -> usize {
        load_layout(store).await.unwrap().tabs[0].column_count()
    }

    #[tokio::test]
    async fn a_page_opened_from_a_chat_leaves_every_tab_alone() {
        let store = scratch_store("chat-panel");
        store
            .save(&json!({
                "tabs": [{ "id": "a", "columns": 1, "screens": ["chat"] }],
                "activeTabId": "a",
                "activatedAt": 1,
                "activatedBy": "browser"
            }))
            .await
            .unwrap();
        let input = |value: Value| serde_json::from_value::<OpenInput>(value).unwrap();
        let out = open(
            &store,
            Some("c1"),
            input(json!({ "screen": "ext:browser", "sizes": [1, 3] })),
        )
        .await
        .unwrap();
        assert_eq!(out.placement, Placement::ChatPanel);
        assert_eq!((out.tab_id, out.activated), (None, false));
        assert_eq!(out.sizes, vec![0.75]);
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["tabs"][0]["screens"], json!(["chat"]));
        // Nobody is moved to another tab for a chat they may not be looking at.
        assert_eq!(doc["activatedBy"], "browser");
        assert_eq!(
            doc["chatPanels"]["c1"]["panels"][0]["screen"],
            "ext:browser"
        );

        // Without a chat, as for a page of every chat (`chat_to_open_for`), it
        // goes where it always did.
        let shared = open(&store, None, input(json!({ "screen": "ext:kanban" })))
            .await
            .unwrap();
        assert_eq!(shared.tab_id.as_deref(), Some("a"));
        open(&store, None, input(json!({ "screen": "ext:ide" })))
            .await
            .unwrap();
        // Every chat shares the IDE now, so the chat uses that one.
        let reused = open(&store, Some("c1"), input(json!({ "screen": "ext:ide" })))
            .await
            .unwrap();
        assert_eq!(reused.placement, Placement::Existing);
        // Its columns take a width each.
        let columns = doc_columns(&store).await;
        let widths = json!({ "screen": "ext:ide", "sizes": vec![1; columns] });
        assert!(open(&store, Some("c1"), input(widths)).await.is_ok());
        // So does a chat's own panel, counted into the tab, or two in all.
        let mut widths = vec![1; columns + 1];
        widths[1] = 2;
        let counted = json!({ "screen": "ext:browser", "sizes": widths });
        let out = open(&store, Some("c2"), input(counted)).await.unwrap();
        assert_eq!(out.sizes, vec![2.0 / (columns + 2) as f64]);
        let wrong = json!({ "screen": "ext:browser", "sizes": vec![1; columns + 5] });
        assert!(open(&store, Some("c2"), input(wrong)).await.is_err());
        // The whole tab is no width a panel can have.
        let wrong = json!({ "screen": "ext:browser", "sizes": [1e-20, 1] });
        assert!(open(&store, Some("c2"), input(wrong)).await.is_err());
        let _ = std::fs::remove_dir_all(store.dir().await);
    }

    #[test]
    fn a_filter_is_for_the_conversation_whose_turn_asks() {
        let chat = |extra: Value, turn: Option<&str>| {
            let mut input = json!({ "screen": "traces", "traces": { "status": "error" } });
            for (key, value) in extra.as_object().unwrap() {
                input[key] = value.clone();
            }
            chat_to_filter_for(
                &serde_json::from_value(input).unwrap(),
                turn.map(str::to_string),
            )
            .ok()
        };
        let own = Some("c1".to_string());
        assert_eq!(chat(json!({}), Some("c1")), own);
        assert_eq!(chat(json!({ "conversation_id": "c1" }), Some("c1")), own);
        // An input alone names nobody, and never somebody else.
        assert_eq!(chat(json!({ "conversation_id": "c2" }), Some("c1")), None);
        assert_eq!(chat(json!({ "conversation_id": "c1" }), None), None);
        assert_eq!(chat(json!({}), None), None);
        // Not into what every conversation shows, and only for Traces.
        assert_eq!(chat(json!({ "belongs_to": "workspace" }), Some("c1")), None);
        assert_eq!(chat(json!({ "placement": "new-tab" }), Some("c1")), None);
        assert_eq!(chat(json!({ "screen": "ext:ide" }), Some("c1")), None);
    }

    #[tokio::test]
    async fn a_filter_opens_the_conversations_own_traces_and_leaves_the_shared_one() {
        let store = scratch_store("traces-filter");
        let filtered = |status: &str| {
            serde_json::from_value::<OpenInput>(
                json!({ "screen": "traces", "traces": { "status": status } }),
            )
            .unwrap()
        };
        let out = open(&store, Some("c1"), filtered("error")).await.unwrap();
        // The default tab shows Traces to everybody already; that one stays as it is.
        assert_eq!(out.placement, Placement::ChatPanel);
        assert!(!out.activated);
        let layout = store.load().await.unwrap().unwrap();
        assert_ne!(layout["activatedBy"], "function");
        assert!(!layout["tabs"].to_string().contains("asks"));
        let panels = |layout: &Value, chat: &str| layout["chatPanels"][chat]["panels"].clone();
        let first = panels(&layout, "c1")[0]["asks"].clone();
        assert_eq!(first["traces"], json!({ "status": "error" }));
        assert!(layout["chatPanels"]["c2"].is_null());

        // The next one takes its place, in the same panel, with an id of its own.
        open(&store, Some("c1"), filtered("ok")).await.unwrap();
        let layout = store.load().await.unwrap().unwrap();
        let list = panels(&layout, "c1");
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["asks"]["traces"], json!({ "status": "ok" }));
        assert_ne!(list[0]["asks"]["id"], first["id"]);
        let _ = std::fs::remove_dir_all(store.dir().await);
    }

    #[tokio::test]
    async fn a_filter_leaves_the_page_in_front_where_it_is() {
        let store = scratch_store("traces-filter-behind");
        let input = |value: Value| serde_json::from_value::<OpenInput>(value).unwrap();
        let ide = input(json!({ "screen": "ext:ide", "sizes": [0.7, 0.3] }));
        open(&store, Some("c1"), ide).await.unwrap();
        let before = store.load().await.unwrap().unwrap()["chatPanels"]["c1"]["panels"][0].clone();
        let filter = json!({ "screen": "traces", "traces": { "status": "error" },
            "sizes": [0.5, 0.5] });
        open(&store, Some("c1"), input(filter)).await.unwrap();
        let layout = store.load().await.unwrap().unwrap();
        let panels = &layout["chatPanels"]["c1"]["panels"];
        assert_eq!(panels.as_array().unwrap().len(), 1);
        assert_eq!(panels[0]["screen"], "ext:ide");
        assert_eq!(panels[0]["size"], before["size"]);
        assert_eq!(panels[0]["tabs"][1]["screen"], "traces");
        assert_eq!(panels[0]["asks"]["traces"], json!({ "status": "error" }));

        // It goes with the page it is for.
        let mut value = layout.clone();
        assert!(chat_panels::close(&mut value, "c1", "traces", 1));
        assert!(!value.to_string().contains("asks"));
        let _ = std::fs::remove_dir_all(store.dir().await);
    }

    #[tokio::test]
    async fn a_set_computed_before_an_open_is_refused_so_the_open_survives() {
        let store = scratch_store("cas");
        let set_input = |value: Value| serde_json::from_value::<SetInput>(value).unwrap();
        let open_input = |value: Value| serde_json::from_value::<OpenInput>(value).unwrap();
        let tab_a = |screens: Value| json!({ "tabs": [{ "id": "a", "columns": 2, "screens": screens }], "activeTabId": "a" });

        // A browser writes the first layout from an empty store.
        set(
            &store,
            set_input(json!({ "value": tab_a(json!(["chat"])), "expected_revision": 0 })),
        )
        .await
        .unwrap();
        let read = store.load().await.unwrap().unwrap();
        assert_eq!(workspace_store::revision(&read), 1);

        // It reads revision 1 and starts a rename; an agent's open lands first.
        open(&store, None, open_input(json!({ "screen": "traces" })))
            .await
            .unwrap();
        let after_open = store.load().await.unwrap();
        let changed = store.subscribe();
        let mut renamed = read.clone();
        renamed["tabs"][0]["name"] = json!("renamed");
        let refused = set(
            &store,
            set_input(json!({ "value": renamed, "expected_revision": 1 })),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&refused, Error::Remote { code, .. } if code == CODE_CONFLICT),
            "{refused:?}"
        );
        assert_eq!(store.load().await.unwrap(), after_open, "nothing written");
        assert!(!changed.has_changed().unwrap(), "nothing rung");

        // Re-read and re-applied, the rename lands beside the open's traces.
        let mut rebased = after_open.clone().unwrap();
        rebased["tabs"][0]["name"] = json!("renamed");
        set(
            &store,
            set_input(json!({ "value": rebased, "expected_revision": 2 })),
        )
        .await
        .unwrap();
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["tabs"][0]["name"], "renamed");
        assert_eq!(doc["tabs"][0]["screens"], json!(["chat", "traces"]));
        assert_eq!(workspace_store::revision(&doc), 3);

        // Without `expected_revision` (an older bundle) the write is
        // unconditional, and the store still stamps the next revision.
        set(
            &store,
            set_input(json!({ "value": tab_a(json!(["chat"])) })),
        )
        .await
        .unwrap();
        let doc = store.load().await.unwrap().unwrap();
        assert_eq!(doc["tabs"][0]["screens"], json!(["chat"]));
        assert_eq!(workspace_store::revision(&doc), 4);
        let _ = std::fs::remove_dir_all(store.dir().await);
    }
}
