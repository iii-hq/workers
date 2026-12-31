//! Panels an agent opens belong to the agent's chat.
//!
//! `ade::workspace::open` used to put every page into the active tab's
//! columns, which every chat shows: an agent working in one chat put its
//! browser beside all of them. Called from a chat, a page now goes into that
//! chat's own panels, the `chatPanels` key of the layout document the console
//! keeps for pages a person opens (`web/src/lib/chat-panels.ts` has the model
//! and draws them).
//!
//! Which chat is calling decides where a page is shown, nothing else.

use std::sync::{Mutex, PoisonError};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use super::traces_filter::TracesFilter;
use super::workspace::{BelongsTo, Direction};

/// Whose a page is, by screen, as the page itself says (`belongsTo`). This
/// worker can't see that; a browser that has loaded the page writes it into the
/// layout document (`web/src/hooks/use-page-owners.ts`).
const OWNERS_KEY: &str = "pageOwners";
/// The pages that are a chat's own when the document says nothing; the same two
/// are named in `web/src/lib/chat-panels.ts`.
const CHAT_PAGES: [&str; 2] = ["ext:browser", "ext:ide"];

const KEY: &str = "chatPanels";
/// Half of the tab, what the console gives a page opened beside a chat.
const DEFAULT_SIZE: f64 = 0.5;
/// Chats whose panels are remembered, sub-agents counted, as in the console.
const MAX_CHATS: usize = 300;
const LOOKUP_TIMEOUT_MS: u64 = 2_000;

/// One panel of the calling chat, as `ade::workspace::list` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ChatPanelSummary {
    /// The page in front.
    pub screen: String,
    /// The panel's other pages, open as tabs behind `screen`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<String>,
    /// Share of the tab's width.
    pub size: f64,
}

/// Whether `screen` is the calling chat's own: what the caller `asked` for,
/// else what the page says, else the pages known to be.
pub fn is_chat_page(screen: &str, asked: Option<BelongsTo>, layout: &Value) -> bool {
    if !screen.starts_with(super::workspace::EXT_SCREEN_PREFIX) {
        return false;
    }
    match asked {
        Some(asked) => asked == BelongsTo::Chat,
        None => match layout[OWNERS_KEY][screen].as_str() {
            Some("chat") => true,
            Some("workspace") => false,
            _ => CHAT_PAGES.contains(&screen),
        },
    }
}

fn panels_of<'a>(layout: &'a Value, chat: &str) -> &'a [Value] {
    layout
        .get(KEY)
        .and_then(|chats| chats.get(chat))
        .and_then(|set| set.get("panels"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Whether the console draws this panel (`parsePanel`), or drops it.
fn is_drawn(panel: &Value) -> bool {
    panel["id"].as_str().is_some_and(|id| !id.is_empty()) && panel["screen"].is_string()
}

fn side_of(panel: &Value) -> &str {
    match panel["side"].as_str() {
        Some("left") => "left",
        _ => "right",
    }
}

/// Every screen a panel holds: the one in front and its other tabs.
fn holds(panel: &Value, screen: &str) -> bool {
    panel["screen"] == screen
        || panel["tabs"]
            .as_array()
            .is_some_and(|tabs| tabs.iter().any(|tab| tab["screen"] == screen))
}

pub fn has(layout: &Value, chat: &str, screen: &str) -> bool {
    panels_of(layout, chat)
        .iter()
        .any(|panel| is_drawn(panel) && holds(panel, screen))
}

pub fn list(layout: &Value, chat: &str) -> Vec<ChatPanelSummary> {
    panels_of(layout, chat)
        .iter()
        .filter(|panel| is_drawn(panel))
        .filter_map(|panel| {
            let screen = panel["screen"].as_str()?;
            Some(ChatPanelSummary {
                screen: screen.to_string(),
                tabs: panel["tabs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|tab| tab["screen"].as_str())
                    .filter(|other| *other != screen)
                    .map(str::to_string)
                    .collect(),
                size: panel["size"].as_f64().unwrap_or(DEFAULT_SIZE),
            })
        })
        .collect()
}

/// Write `list` back for `chat`, stamped so that the longest unchanged chats
/// are the ones let go; a chat without panels is forgotten.
fn store(layout: &mut Value, chat: &str, mut list: Vec<Value>, now: i64) {
    for panel in &mut list {
        // A filter goes with the page it is for.
        if !holds(panel, TRACES)
            && let Some(panel) = panel.as_object_mut()
        {
            panel.remove(ASKS);
        }
    }
    let Some(document) = layout.as_object_mut() else {
        return;
    };
    let chats = document.entry(KEY).or_insert_with(|| json!({}));
    if !chats.is_object() {
        *chats = json!({});
    }
    let Some(chats) = chats.as_object_mut() else {
        return;
    };
    chats.remove(chat);
    if list.is_empty() {
        return;
    }
    while chats.len() >= MAX_CHATS {
        let oldest = chats
            .iter()
            .min_by_key(|(_, set)| set["at"].as_i64().unwrap_or(0))
            .map(|(id, _)| id.clone());
        let Some(oldest) = oldest else { break };
        chats.remove(&oldest);
    }
    chats.insert(chat.to_string(), json!({ "at": now, "panels": list }));
}

/// The screen an agent may open with a filter.
pub const TRACES: &str = "traces";
/// What that filter is kept under, in the panel that shows the page.
const ASKS: &str = "asks";

/// The panels `chat` has, for `ask` to compare with.
pub fn snapshot(layout: &Value, chat: &str) -> Vec<Value> {
    panels_of(layout, chat).to_vec()
}

/// Leave `filter` with the panel in which `chat` has just opened Traces, in
/// place of an earlier one. The console shows whose it is, and a person may
/// turn it down; `id` tells one from the next.
///
/// The person may be using a panel that was there `before`, and nobody here
/// knows: it keeps its width and the page in front, Traces waits behind that.
pub fn ask(layout: &mut Value, chat: &str, before: &[Value], id: String, filter: &TracesFilter) {
    let panels = layout
        .get_mut(KEY)
        .and_then(|chats| chats.get_mut(chat))
        .and_then(|set| set.get_mut("panels"))
        .and_then(Value::as_array_mut);
    for panel in panels.into_iter().flatten() {
        if let Some(was) = before.iter().find(|was| was["id"] == panel["id"]) {
            panel["screen"] = was["screen"].clone();
            panel["size"] = was["size"].clone();
        }
        let here = holds(panel, TRACES);
        let Some(panel) = panel.as_object_mut() else {
            continue;
        };
        if here {
            panel.insert(ASKS.to_string(), json!({ "id": id, "traces": filter }));
        } else {
            panel.remove(ASKS);
        }
    }
}

/// Show `screen` beside `chat`: bring it to the front where the chat already
/// has it, else a tab in the chat's panel on that side, else a new panel.
/// `size` is the panel's share of the tab. Returns whether the chat had it.
pub fn open(
    layout: &mut Value,
    chat: &str,
    screen: &str,
    direction: Direction,
    size: Option<f64>,
    new_id: impl Fn() -> String,
    now: i64,
) -> bool {
    let mut list: Vec<Value> = panels_of(layout, chat)
        .iter()
        .filter(|panel| is_drawn(panel))
        .cloned()
        .collect();
    let side = match direction {
        Direction::Right => "right",
        Direction::Left => "left",
    };
    let held = list.iter().position(|panel| holds(panel, screen));
    // A panel the person moved elsewhere is theirs to fill.
    let beside = list
        .iter()
        .position(|panel| side_of(panel) == side && panel.get("after").is_none());
    match held.or(beside) {
        Some(at) => {
            let panel = &mut list[at];
            if held.is_none() {
                let mut tabs = panel["tabs"].as_array().cloned().unwrap_or_default();
                if tabs.is_empty() {
                    tabs.push(json!({ "id": panel["id"], "screen": panel["screen"] }));
                }
                tabs.push(json!({ "id": new_id(), "screen": screen }));
                panel["tabs"] = Value::Array(tabs);
            }
            panel["screen"] = json!(screen);
            if let Some(size) = size {
                panel["size"] = json!(size);
            }
        }
        None => {
            let panel = json!({
                "id": new_id(),
                "screen": screen,
                "size": size.unwrap_or(DEFAULT_SIZE),
                "side": side,
            });
            // Right beside the chat, before the panels that are further out.
            match direction {
                Direction::Right => list.insert(0, panel),
                Direction::Left => list.push(panel),
            }
        }
    }
    store(layout, chat, list, now);
    held.is_some()
}

/// Close `screen` in `chat`'s panels. Whether it was there.
pub fn close(layout: &mut Value, chat: &str, screen: &str, now: i64) -> bool {
    let before = panels_of(layout, chat).to_vec();
    if !before.iter().any(|panel| holds(panel, screen)) {
        return false;
    }
    let kept = before
        .into_iter()
        .filter_map(|mut panel| {
            if !holds(&panel, screen) {
                return Some(panel);
            }
            let tabs: Vec<Value> = panel["tabs"]
                .as_array()?
                .iter()
                .filter(|tab| tab["screen"] != screen)
                .cloned()
                .collect();
            let next = tabs.last()?.clone();
            if panel["screen"] == screen {
                panel["screen"] = next["screen"].clone();
            }
            panel["tabs"] = Value::Array(tabs);
            Some(panel)
        })
        .collect();
    store(layout, chat, kept, now);
    true
}

/// `close` for every chat, for a caller that is none.
pub fn close_everywhere(layout: &mut Value, screen: &str, now: i64) -> bool {
    let chats: Vec<String> = layout
        .get(KEY)
        .and_then(Value::as_object)
        .map(|panels| panels.keys().cloned().collect())
        .unwrap_or_default();
    let mut closed = false;
    for chat in &chats {
        closed |= close(layout, chat, screen, now);
    }
    closed
}

/// What `tabs.follow_chat` said when it could be read last.
static FOLLOWED: Mutex<Option<bool>> = Mutex::new(None);

/// Whether panels belong to chats (`tabs.follow_chat`). While it can't be read
/// it stays what it was last, and the log says so. Asked once, an open doesn't
/// wait for retries.
pub async fn follow_chat(iii: &IIIClient) -> bool {
    let request = CallRequest {
        function_id: "configuration::get".to_string(),
        payload: json!({ "id": crate::configuration::config_id() }),
        action: None,
        timeout_ms: Some(LOOKUP_TIMEOUT_MS),
    };
    let answer: Result<Value, Error> = iii.call(request.namespace("default")).await;
    let mut last = FOLLOWED.lock().unwrap_or_else(PoisonError::into_inner);
    follows(answer, &mut last)
}

/// The setting in `answer`, on where the entry doesn't name it: that is the
/// default, and it counts too for a setting nobody could read yet.
fn follows(answer: Result<Value, Error>, last: &mut Option<bool>) -> bool {
    match answer {
        Ok(entry) => *last.insert(
            entry
                .pointer("/value/tabs/follow_chat")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        ),
        Err(error) => {
            let follow_chat = last.unwrap_or(true);
            tracing::warn!(%error, follow_chat, "tabs.follow_chat could not be read");
            follow_chat
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn ids() -> impl Fn() -> String {
        let next = Cell::new(0);
        move || {
            next.set(next.get() + 1);
            format!("pane-{}", next.get())
        }
    }

    fn opened(layout: &mut Value, chat: &str, screen: &str, id: &impl Fn() -> String) -> bool {
        open(layout, chat, screen, Direction::Right, None, id, 7)
    }

    #[test]
    fn a_setting_that_cannot_be_read_stays_what_it_was() {
        let entry = |tabs: Value| Ok(json!({ "value": { "tabs": tabs } }));
        let lost = || Err(Error::Timeout);
        let mut last = None;
        // Never read yet: the default.
        assert!(follows(lost(), &mut last));
        assert_eq!(last, None);
        assert!(!follows(entry(json!({ "follow_chat": false })), &mut last));
        assert!(!follows(lost(), &mut last));
        // An entry without the key is the default again.
        assert!(follows(entry(json!({})), &mut last));
        assert!(follows(lost(), &mut last));
    }

    #[test]
    fn a_page_goes_to_the_calling_chat_only() {
        let id = ids();
        let mut layout = json!({ "tabs": [{ "id": "a", "screens": ["chat"] }], "newer": 1 });
        assert!(!opened(&mut layout, "c1", "ext:browser", &id));
        assert_eq!(
            layout,
            json!({
                "tabs": [{ "id": "a", "screens": ["chat"] }],
                "newer": 1,
                "chatPanels": { "c1": { "at": 7, "panels": [
                    { "id": "pane-1", "screen": "ext:browser", "size": 0.5, "side": "right" }
                ] } }
            })
        );
        assert!(opened(&mut layout, "c1", "ext:browser", &id));
        assert!(list(&layout, "c2").is_empty());
        assert_eq!(list(&layout, "c1").len(), 1);
    }

    #[test]
    fn a_second_page_joins_the_panel_as_a_tab_and_keeps_the_first() {
        let id = ids();
        let mut layout = json!({});
        opened(&mut layout, "c1", "ext:browser", &id);
        opened(&mut layout, "c1", "ext:ide", &id);
        let panel = &layout["chatPanels"]["c1"]["panels"][0];
        assert_eq!(panel["screen"], "ext:ide");
        assert_eq!(
            panel["tabs"],
            json!([
                { "id": "pane-1", "screen": "ext:browser" },
                { "id": "pane-2", "screen": "ext:ide" }
            ])
        );
        // Both are reported, the one in front first.
        let listed = list(&layout, "c1");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].screen, "ext:ide");
        assert_eq!(listed[0].tabs, ["ext:browser"]);
        // Back to the first: nothing new is made.
        assert!(opened(&mut layout, "c1", "ext:browser", &id));
        assert_eq!(
            layout["chatPanels"]["c1"]["panels"][0]["screen"],
            "ext:browser"
        );

        assert!(close(&mut layout, "c1", "ext:browser", 8));
        assert_eq!(layout["chatPanels"]["c1"]["panels"][0]["screen"], "ext:ide");
        assert!(close(&mut layout, "c1", "ext:ide", 8));
        assert_eq!(layout["chatPanels"], json!({}));
        assert!(!close(&mut layout, "c1", "ext:ide", 8));
    }

    #[test]
    fn the_longest_unchanged_chat_is_let_go() {
        let id = ids();
        let mut layout = json!({});
        for i in 0..=MAX_CHATS as i64 {
            // The newest sorts first.
            let chat = format!("chat-{}", 500 - i);
            open(
                &mut layout,
                &chat,
                "ext:ide",
                Direction::Right,
                None,
                &id,
                i,
            );
        }
        assert_eq!(layout["chatPanels"].as_object().unwrap().len(), MAX_CHATS);
        assert!(list(&layout, "chat-500").is_empty());
        assert_eq!(list(&layout, "chat-400").len(), 1);
    }

    #[test]
    fn a_caller_without_a_chat_closes_it_everywhere() {
        let id = ids();
        let mut layout = json!({});
        opened(&mut layout, "c1", "ext:ide", &id);
        opened(&mut layout, "c2", "ext:ide", &id);
        assert!(close_everywhere(&mut layout, "ext:ide", 8));
        assert_eq!(layout["chatPanels"], json!({}));
    }

    #[test]
    fn a_panel_the_console_would_drop_does_not_count_as_open() {
        let mut layout =
            json!({ "chatPanels": { "c1": { "at": 1, "panels": [{ "screen": "ext:ide" }] } } });
        assert!(!has(&layout, "c1", "ext:ide"));
        assert!(!opened(&mut layout, "c1", "ext:ide", &ids()));
        assert_eq!(layout["chatPanels"]["c1"]["panels"][0]["id"], "pane-1");
    }

    #[test]
    fn malformed_panels_are_replaced_not_trusted() {
        let mut layout = json!({ "chatPanels": "no" });
        assert!(!opened(&mut layout, "c1", "ext:ide", &ids()));
        assert_eq!(list(&layout, "c1").len(), 1);
    }

    #[test]
    fn whose_page_it_is() {
        let nothing = json!({});
        assert!(is_chat_page("ext:browser", None, &nothing));
        assert!(!is_chat_page("ext:kanban", None, &nothing));
        assert!(is_chat_page("ext:kanban", Some(BelongsTo::Chat), &nothing));
        assert!(!is_chat_page(
            "ext:browser",
            Some(BelongsTo::Workspace),
            &nothing
        ));
        assert!(!is_chat_page("traces", Some(BelongsTo::Chat), &nothing));

        // What the page says counts before the names known here, and what the
        // caller asked for before both.
        let said = json!({ "pageOwners": {
            "ext:notes": "chat", "ext:browser": "workspace", "ext:ide": 7, "traces": "chat"
        } });
        assert!(is_chat_page("ext:notes", None, &said));
        assert!(!is_chat_page(
            "ext:notes",
            Some(BelongsTo::Workspace),
            &said
        ));
        assert!(!is_chat_page("ext:browser", None, &said));
        assert!(is_chat_page("ext:ide", None, &said));
        assert!(!is_chat_page("traces", None, &said));
        assert!(!is_chat_page(
            "ext:notes",
            None,
            &json!({ "pageOwners": [] })
        ));
    }
}
