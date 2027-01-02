//! Conversation search, anchored navigation and the artifacts and edits pickers.
use super::preview::{Preview, Source};
use super::{
    App, Engine, Focus, Item, PaneRequest, PickItem, Picker, Popup, Purpose, Reply, SessionMeta,
    Tone, View, err, parse,
};
use crate::engine::Call;
use crate::images;
use crate::model::{blocks, entries_from, role};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Deserialize)]
pub(crate) struct Hits {
    pub(super) results: Vec<Hit>,
    /// Side chats among them, which the picker leaves out: so not said as a number.
    archived_matches: Option<usize>,
}

impl Hits {
    pub(super) fn status(&self, loaded: bool, shown: usize) -> String {
        let status = search_status(loaded, shown, self.results.len());
        match self.archived_matches {
            Some(_) => format!("{status} · archived chats match too"),
            None => status.to_owned(),
        }
    }
}

#[derive(Default)]
pub(super) struct Browser {
    pub(super) tail_generation: u64,
    pub(super) jump: Option<String>,
    pub(super) search_due: Option<Instant>,
    pub(super) search_entries: HashMap<String, String>,
    pub(super) hits: Option<Hits>,
    ticket: u64,
    rows: Vec<PanelRow>,
    review_pending: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Hit {
    pub(super) session_id: String,
    pub(super) title: String,
    pub(super) snippet: Option<Snippet>,
    pull_request: Option<HitPullRequest>,
    branch: Option<String>,
}
#[derive(Debug, Deserialize)]
struct HitPullRequest {
    repo: String,
    number: u64,
}
impl Hit {
    /// Why a hit without a message to show was found.
    pub(super) fn reason(&self) -> String {
        match (&self.pull_request, &self.branch) {
            (Some(pr), _) => format!("{}#{}", pr.repo, pr.number),
            (None, Some(branch)) => branch.clone(),
            (None, None) => "Title match".into(),
        }
    }
}
#[derive(Debug, Deserialize)]
pub(super) struct Snippet {
    pub(super) entry_id: String,
    pub(super) text: String,
}

#[derive(Debug)]
pub(crate) struct PanelRow {
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) body: String,
    pub(super) hunks: Vec<super::changes::Hunk>,
    pub(super) entry: Option<String>,
    session: Option<String>,
    side: bool,
    image: Option<Source>,
}

#[derive(Debug)]
pub(crate) enum SideResult {
    Open(String),
    Review {
        side: String,
        draft: String,
        ticket: u64,
        hunk: usize,
        file: String,
    },
    Return(String),
    Kept(String),
    Summary(String, String),
    Notice(String),
}

#[derive(Debug)]
pub(crate) enum Response {
    Search(u64, Result<Hits, String>),
    Panel(u64, Result<Vec<PanelRow>, String>),
    Image(u64, Result<crate::graphics::Picture, String>),
    Side(u64, Result<SideResult, String>),
    ReviewSide(u64, Result<SideResult, String>),
}

pub(super) async fn get_meta(engine: &impl Call, id: &str) -> Result<Value> {
    let v = engine
        .call("session::get", json!({"session_id":id}))
        .await?;
    v.get("meta")
        .filter(|m| m["session_id"] == id)
        .cloned()
        .context("Conversation no longer exists")
}

pub(super) async fn prepare_existing(
    engine: &Engine,
    id: &str,
    meta: Option<SessionMeta>,
    request: &mut Value,
) -> Result<()> {
    let meta = match meta {
        Some(meta) => meta,
        None => parse(get_meta(engine, id).await?)?,
    };
    let may_need_first_turn = meta.side_parent().is_none()
        && (meta.forked_from.is_some()
            || meta.metadata.get("external_source").is_some()
            || (meta.message_count == Some(0) && meta.metadata.get("tui_draft_agent").is_some()));
    let first_turn = may_need_first_turn
        && engine
            .call("harness::status", json!({"session_id":id}))
            .await?
            .is_null();
    apply_session_options(&meta, first_turn, request);
    Ok(())
}

fn apply_session_options(meta: &SessionMeta, first_turn: bool, request: &mut Value) {
    if meta.side_parent().is_some() {
        // The engine owns the side chat's frozen model and function policy.
        let metadata = request["options"]["metadata"].take();
        request["options"] = json!({"metadata": metadata});
        if let Some(object) = request.as_object_mut() {
            object.remove("provider");
            object.remove("model");
        }
        return;
    }
    if !first_turn {
        return;
    }
    if meta.message_count == Some(0)
        && let Some(agent) = meta.metadata["tui_draft_agent"].as_str()
    {
        request["options"]["agent"] = json!(agent);
        if let Some(root) = meta.root() {
            request["options"]["metadata"]["fs_scope"] = json!({"root":root});
        }
        if request.get("model").is_none()
            && let Some((provider, model)) = meta.metadata["tui_draft_model"]
                .as_str()
                .and_then(|m| m.split_once("::"))
        {
            request["provider"] = json!(provider);
            request["model"] = json!(model);
        }
    } else if (meta.metadata.get("external_source").is_some() || meta.forked_from.is_some())
        && let Some(root) = meta.root()
    {
        // Imported sessions and forks may have no previous harness turn to inherit.
        request["options"]["metadata"]["fs_scope"] = json!({"root": root});
        if request.get("model").is_none()
            && let Some((provider, model)) = meta.model_key().and_then(|k| k.split_once("::"))
        {
            request["provider"] = json!(provider);
            request["model"] = json!(model);
        }
    }
}

/// The most hits `session::search` returns. It cannot leave side chats out,
/// so they are dropped here, and asking for the most keeps the most roots.
const SEARCH_LIMIT: usize = 100;

/// The picker's status for a search that showed `shown` of `hits` hits.
/// When every hit of a full reply was a side chat, more matches may sit
/// past the limit: the person is told to refine instead of "no matches".
fn search_status(loaded: bool, shown: usize, hits: usize) -> &'static str {
    if !loaded {
        "Loading sessions…"
    } else if shown > 0 {
        "Enter opens matching message · L/→ sub-agents · Esc closes"
    } else if hits >= SEARCH_LIMIT {
        "No matching conversations among the 100 best hits; refine the search"
    } else {
        "No matching conversations"
    }
}

impl App {
    pub(crate) fn conversation_root(&self) -> Option<&str> {
        let Some(id) = self.current.as_deref() else {
            return Some(&self.cwd);
        };
        self.current_meta()
            .and_then(SessionMeta::root)
            .or_else(|| self.sessions.created_here(id).then_some(self.cwd.as_str()))
    }

    pub(super) fn search_changed(&mut self) {
        let Some(Popup::Picker(p)) = &mut self.popup else {
            return;
        };
        if p.purpose != Purpose::Session {
            return;
        }
        if p.query.trim().is_empty() {
            self.open_sessions();
            return;
        }
        self.browse.ticket += 1;
        p.ticket = self.browse.ticket;
        p.items.clear();
        self.browse.hits = None;
        self.browse.search_entries.clear();
        p.status = "Searching messages…".into();
        self.browse.search_due = Some(Instant::now() + Duration::from_millis(180));
    }

    pub(super) fn tick_search(&mut self) {
        if !self.browse.search_due.is_some_and(|t| t <= Instant::now()) {
            return;
        }
        self.browse.search_due = None;
        let Some(Popup::Picker(p)) = &self.popup else {
            return;
        };
        if p.purpose != Purpose::Session || p.query.trim().is_empty() {
            return;
        }
        let (ticket, query) = (p.ticket, p.query.clone());
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::search",
                    json!({"query":query,"roots":true,"kinds":["user"],"limit":SEARCH_LIMIT,
                        "archived":"exclude","count_archived":true}),
                )
                .await
                .and_then(parse::<Hits>)
                .map_err(err);
            Reply::Browser(Response::Search(ticket, result))
        });
    }

    pub(super) fn choose_session(&mut self, id: String) {
        let entry = self.browse.search_entries.get(&id).cloned();
        if self.aside_parent.is_some() {
            self.pane_request = Some(PaneRequest::Main {
                id: Some(id),
                entry,
            });
            return;
        }
        self.open_session(id);
        if let Some(entry) = entry {
            self.jump_here(entry);
        }
    }

    pub(super) fn jump_here(&mut self, entry: String) {
        self.view = View::Chat;
        self.sync();
        if self.items.iter().any(|i| i.contains_entry(&entry)) {
            self.reveal_entry(&entry);
        } else {
            self.browse.tail_generation += 1;
            self.browse.jump = Some(entry);
            self.load_tail(false);
        }
    }

    pub(super) fn reveal_entry(&mut self, entry: &str) {
        let text_block = self.items.iter().position(|i| {
            matches!(i, Item::Text { .. } | Item::User { .. }) && i.contains_entry(entry)
        });
        if let Some(at) =
            text_block.or_else(|| self.items.iter().position(|i| i.contains_entry(entry)))
        {
            self.focus_to(Focus::Transcript);
            self.sel_item = Some(at);
            self.reveal_selection = true;
            self.view_version += 1;
        } else {
            self.notify(
                "The source entry has no visible transcript block",
                Tone::Info,
            );
        }
    }

    pub(super) fn open_panel(&mut self, purpose: Purpose) {
        let artifacts = purpose == Purpose::Artifacts;
        let mut draft_rows = Vec::new();
        if artifacts {
            let text = self.field.base_text(&self.composer);
            let mut seen = std::collections::HashSet::new();
            for n in images::placeholder_numbers(&text) {
                if seen.insert(n)
                    && let Some(image) = self.images.share(n)
                {
                    let mut row = PanelRow::detail(
                        format!("Draft · Image #{n}"),
                        image.mime.clone(),
                        images::describe(n, &image),
                        None,
                    );
                    row.image = Some(Source::Draft(image));
                    draft_rows.push(row);
                }
            }
        }
        if self.current.is_none() && draft_rows.is_empty() {
            self.notify("Open a conversation first", Tone::Info);
            return;
        }
        self.browse.ticket += 1;
        let ticket = self.browse.ticket;
        let mut picker = Picker::new(
            if artifacts {
                "Artifacts"
            } else {
                "Edits in turn"
            },
            purpose,
            Vec::new(),
        );
        picker.ticket = ticket;
        self.browse.rows.clear();
        self.browse.append_rows(&mut picker, draft_rows);
        let Some(id) = self.current.clone() else {
            self.popup = Some(Popup::Picker(picker));
            return;
        };
        picker.status = "Loading…".into();
        self.popup = Some(Popup::Picker(picker));
        let engine = self.engine.clone();
        let selected = (self.focus == Focus::Transcript)
            .then(|| self.selected_item())
            .flatten()
            .map(|i| i.entry_id().to_string());
        let running = self.is_working();
        self.spawn(async move {
            let result = if artifacts {
                engine
                    .call("harness::context-items", json!({"session_id":id}))
                    .await
                    .and_then(artifact_rows)
            } else {
                super::changes::load(&engine, &id, selected.as_deref(), running).await
            };
            Reply::Browser(Response::Panel(ticket, result.map_err(err)))
        });
    }

    /// The images of message `entry`, read from the entry itself (see
    /// `message_image_rows`); one image opens at once.
    pub(super) fn open_message_images(&mut self, entry: String) {
        let Some(id) = self.current.clone() else {
            self.notify("Open a conversation first", Tone::Info);
            return;
        };
        self.browse.ticket += 1;
        let ticket = self.browse.ticket;
        let mut picker = Picker::new("Message images", Purpose::Artifacts, Vec::new());
        picker.ticket = ticket;
        picker.status = "Loading…".into();
        picker.image_entry = Some(entry.clone());
        self.browse.rows.clear();
        self.popup = Some(Popup::Picker(picker));
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::messages-range",
                    json!({"session_id":id,"entry_ids":[entry],"include_image_data":false}),
                )
                .await
                .and_then(|v| message_image_rows(&id, &entry, &v));
            Reply::Browser(Response::Panel(ticket, result.map_err(err)))
        });
    }

    pub(super) fn open_row(&mut self, back: Picker, value: &str) {
        let Some(row) = value
            .parse::<usize>()
            .ok()
            .and_then(|i| self.browse.rows.get(i))
        else {
            return;
        };
        if let Some(id) = row.session.clone() {
            if row.side
                && let Some(parent) = self.current.clone()
            {
                self.pane_request = Some(PaneRequest::Side { parent, id });
            } else {
                self.open_session(id);
            }
            return;
        }
        if !row.hunks.is_empty() {
            self.popup = Some(Popup::Review {
                file: row.label.clone(),
                hunks: row.hunks.clone(),
                layout: Default::default(),
                at: 0,
                scroll: 0,
                back,
            });
            return;
        }
        let title = row.label.clone();
        let entry = row.entry.clone();
        let mut body = row.body.clone();
        let preview = row.image.clone().map(|source| {
            let Some(graphics) = self.graphics else {
                body = format!("Kitty image preview is unavailable in this terminal.\n\n{body}");
                return Preview::WaitingForTerminal(value.to_owned());
            };
            self.browse.ticket += 1;
            let ticket = self.browse.ticket;
            let engine = self.engine.clone();
            let session = self.current.clone();
            let root = self.conversation_root().map(str::to_owned);
            self.spawn(async move {
                let result = source
                    .load(engine, session, root, graphics)
                    .await
                    .map_err(err);
                Reply::Browser(Response::Image(ticket, result))
            });
            Preview::Loading(ticket)
        });
        self.popup = Some(Popup::Detail {
            title,
            body,
            scroll: 0,
            layout: Default::default(),
            entry,
            preview,
            back,
        });
    }

    pub(super) fn kitty_graphics_confirmed(&mut self) {
        self.graphics
            .get_or_insert_with(crate::graphics::Graphics::confirmed);
        match self.popup.take() {
            Some(Popup::Detail {
                back,
                preview: Some(Preview::WaitingForTerminal(value)),
                ..
            }) => self.open_row(back, &value),
            popup => self.popup = popup,
        }
    }

    pub(super) fn browser_reply(&mut self, reply: Response) {
        match reply {
            Response::Search(ticket, result) => {
                let Some(Popup::Picker(p)) = &mut self.popup else {
                    return;
                };
                if p.ticket != ticket || p.purpose != Purpose::Session {
                    return;
                }
                match result {
                    Ok(hits) => {
                        self.browse.hits = Some(hits);
                        self.refresh_session_picker();
                    }
                    Err(e) => p.status = e,
                }
            }
            Response::Panel(ticket, result) => {
                let Some(Popup::Picker(p) | Popup::Detail { back: p, .. }) = &mut self.popup else {
                    return;
                };
                if p.ticket != ticket {
                    return;
                }
                match result {
                    Ok(rows) => {
                        self.browse.append_rows(p, rows);
                        p.status = if p.items.is_empty() {
                            "No items found".into()
                        } else {
                            String::new()
                        };
                        if p.image_entry.is_some() && p.items.len() == 1 {
                            let value = p.items[0].value.clone();
                            if let Some(Popup::Picker(p)) = self.popup.take() {
                                self.open_row(p, &value);
                            }
                        }
                    }
                    Err(e) => p.status = e,
                }
            }
            Response::Image(ticket, result) => {
                let Some(Popup::Detail {
                    preview,
                    body,
                    layout,
                    ..
                }) = &mut self.popup
                else {
                    return;
                };
                if !matches!(preview, Some(Preview::Loading(wanted)) if *wanted == ticket) {
                    return;
                }
                match result {
                    Ok(image) => *preview = Some(Preview::Ready(ticket, image)),
                    Err(error) => {
                        *preview = None;
                        *body = format!("Image preview unavailable · {error}\n\n{body}");
                        layout.1.clear();
                    }
                }
            }
            Response::ReviewSide(nav, result) => {
                self.browse.review_pending = false;
                self.browser_reply(Response::Side(nav, result));
            }
            Response::Side(nav, result) => match result {
                Ok(SideResult::Review {
                    side,
                    draft,
                    ticket,
                    hunk,
                    file,
                }) => {
                    if nav == self.navigation
                        && matches!(&self.popup, Some(Popup::Review { back, at, file: current, .. }) if back.ticket == ticket && *at == hunk && current == &file)
                        && let Some(parent) = self.current.clone()
                    {
                        self.pane_request = Some(PaneRequest::Review {
                            parent,
                            id: side,
                            draft,
                        });
                    }
                }
                Ok(SideResult::Open(id)) => {
                    self.refresh_sessions_soon();
                    if nav == self.navigation
                        && let Some(parent) = self.current.clone()
                    {
                        self.pane_request = Some(PaneRequest::Side { parent, id });
                    } else {
                        self.notify(format!("Conversation ready · :e {id}"), Tone::Info);
                    }
                }
                Ok(SideResult::Return(parent) | SideResult::Kept(parent)) => {
                    if nav == self.navigation {
                        self.pane_request = Some(PaneRequest::Return {
                            parent,
                            summary: None,
                        });
                    }
                }
                Ok(SideResult::Summary(parent, summary)) => {
                    if nav == self.navigation {
                        self.pane_request = Some(PaneRequest::Return {
                            parent,
                            summary: Some(summary),
                        });
                    } else {
                        self.remember(summary);
                        self.notify("Summary is in input history (Up)", Tone::Info);
                    }
                }
                Ok(SideResult::Notice(note)) => {
                    if nav == self.navigation
                        && let Some(id) = self.current.clone()
                    {
                        self.read_session(&id);
                    }
                    self.refresh_sessions_soon();
                    self.notify(note, Tone::Info);
                }
                Err(e) => self.notify(e, Tone::Error),
            },
        }
    }

    pub(super) fn ask_about_hunk(
        &mut self,
        file: &str,
        hunk: &super::changes::Hunk,
        at: usize,
        ticket: u64,
    ) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.aside_parent.is_some() {
            self.notify(
                "Open the change in the main pane to start a side chat",
                Tone::Info,
            );
            return;
        }
        if self.browse.review_pending {
            return;
        }
        self.browse.review_pending = true;
        let (engine, nav) = (self.engine.clone(), self.navigation);
        let (entry, draft, file) = (hunk.entry.clone(), hunk.excerpt(file), file.to_owned());
        self.spawn(async move {
            let result = side_action(&engine, "side", &id, Some(entry))
                .await
                .and_then(|result| {
                    let SideResult::Open(side) = result else {
                        anyhow::bail!("Missing side chat");
                    };
                    Ok(SideResult::Review {
                        side,
                        draft,
                        ticket,
                        hunk: at,
                        file,
                    })
                })
                .map_err(err);
            Reply::Browser(Response::ReviewSide(nav, result))
        });
    }

    pub(super) fn side_command(&mut self, command: &str) {
        let Some(id) = self.current.clone() else {
            self.notify("Open a conversation first", Tone::Info);
            return;
        };
        if command == "side-close"
            && (!self.field.base_text(&self.composer).trim().is_empty()
                || self.pending_user.is_some()
                || !self.held_messages().is_empty()
                || self.paste_pending())
            && let Some(parent) = self.aside_parent.clone().or_else(|| {
                self.current_meta()
                    .and_then(SessionMeta::side_parent)
                    .map(str::to_owned)
            })
        {
            self.pane_request = Some(PaneRequest::Return {
                parent,
                summary: None,
            });
            return;
        }
        let selected = self
            .selected_item()
            .filter(|_| self.focus == Focus::Transcript)
            .map(|i| i.entry_id().to_string());
        let nav = self.navigation;
        let engine = self.engine.clone();
        let command = command.to_owned();
        self.spawn(async move {
            let result = side_action(&engine, &command, &id, selected)
                .await
                .map_err(err);
            Reply::Browser(Response::Side(nav, result))
        });
    }
}

async fn side_action(
    engine: &Engine,
    command: &str,
    id: &str,
    entry: Option<String>,
) -> Result<SideResult> {
    let request = json!({"session_id":id});
    if command == "side" {
        let mut request = request;
        if let Some(entry) = entry {
            request["entry_id"] = json!(entry);
        }
        let v = engine.call("harness::side-chat::open", request).await?;
        return Ok(SideResult::Open(
            v["session_id"]
                .as_str()
                .context("Missing side chat id")?
                .to_owned(),
        ));
    }
    let meta = get_meta(engine, id).await?;
    let parent = meta
        .pointer("/metadata/side_chat_of")
        .and_then(Value::as_str)
        .context("Open a side chat first")?
        .to_owned();
    match command {
        "side-close" => {
            engine.call("harness::side-chat::close", request).await?;
            Ok(SideResult::Return(parent))
        }
        "side-keep" => {
            engine.call("harness::side-chat::keep", request).await?;
            Ok(SideResult::Kept(parent))
        }
        "summarize" => {
            engine
                .call("harness::side-chat::summarize", request)
                .await?;
            Ok(SideResult::Notice(
                "Writing a summary · :bring-back adds the finished summary to the parent draft"
                    .into(),
            ))
        }
        "bring-back" => {
            let entry = meta
                .pointer("/metadata/side_chat_summaries")
                .and_then(Value::as_array)
                .and_then(|ids| ids.last())
                .and_then(Value::as_str)
                .context("No finished summary yet · :summarize starts one")?;
            let v = engine
                .call(
                    "session::messages-range",
                    json!({"session_id":id,"entry_ids":[entry],"include_image_data":false}),
                )
                .await?;
            let message = v
                .pointer("/messages/0/message")
                .context("Summary entry is missing")?;
            let text = crate::model::content_text(crate::model::blocks(message));
            ensure!(!text.trim().is_empty(), "Summary is empty");
            Ok(SideResult::Summary(
                parent,
                format!(
                    "From side chat “{}”:\n\n{}",
                    meta["title"].as_str().unwrap_or(id),
                    text.trim()
                ),
            ))
        }
        _ => anyhow::bail!("Unknown side chat action"),
    }
}

fn artifact_rows(v: Value) -> Result<Vec<PanelRow>> {
    let mut rows = Vec::new();
    for (key, kind) in [
        ("pull_requests", "PR"),
        ("links", "Link"),
        ("attachments", "File"),
        ("images", "Image"),
        ("side_chats", "Side chat"),
        ("subagents", "Agent"),
    ] {
        let Some(items) = v.get(key).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let s = |key: &str| item[key].as_str().unwrap_or("");
            let name = match key {
                "pull_requests" => format!("{}#{} {}", s("repo"), item["number"], s("title")),
                "links" => item["title"].as_str().unwrap_or(s("url")).to_owned(),
                "attachments" => s("name").into(),
                "images" => format!("{} · {}", s("direction"), s("mime")),
                "subagents" => item["display"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(s("title"))
                    .to_owned(),
                _ => s("title").to_owned(),
            };
            let detail = ["state", "checks", "direction", "status", "host"]
                .iter()
                .map(|k| s(k))
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let body = [
                "url",
                "path",
                "name",
                "title",
                "mime",
                "size",
                "attachment_id",
                "direction",
                "state",
                "checks",
                "source",
                "count",
                "entry_id",
            ]
            .iter()
            .filter_map(|k| {
                let value = item.get(*k).filter(|v| !v.is_null())?;
                Some(format!(
                    "{k}  {}",
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string())
                ))
            })
            .collect::<Vec<_>>()
            .join("\n");
            rows.push(PanelRow {
                hunks: Vec::new(),
                label: format!("{kind} · {name}"),
                detail,
                body,
                entry: item["entry_id"].as_str().map(str::to_owned),
                session: item["session_id"].as_str().map(str::to_owned),
                side: key == "side_chats",
                image: Source::from_artifact(key, item),
            });
        }
    }
    ensure!(
        v["session_id"].is_string(),
        "Unexpected context-items response"
    );
    if let Some(flags) = v["truncated"].as_object() {
        for (category, _) in flags
            .iter()
            .filter(|(_, value)| value.as_bool() == Some(true))
        {
            rows.push(PanelRow::detail(
                format!("More {category}"),
                "Server limit reached".into(),
                format!("Only the newest {category} are included."),
                None,
            ));
        }
    }
    Ok(rows)
}

/// The image rows of message `entry` in session `session`, from its own
/// blocks in a `session::messages-range` answer. The
/// `harness::context-items` aggregate keeps only the conversation's newest
/// images, so an older message's images can be missing from it. An image
/// with an attachment loads through it, one without from its block's inline
/// data; a file block's bytes are only reachable through its attachment.
fn message_image_rows(session: &str, entry: &str, v: &Value) -> Result<Vec<PanelRow>> {
    let message = entries_from(v)
        .into_iter()
        .find(|e| e.entry_id == entry)
        .and_then(|e| e.message)
        .context("Message is no longer in this conversation")?;
    let direction = if role(&message) == "user" {
        "sent"
    } else {
        "received"
    };
    let images: Vec<Value> = blocks(&message)
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let mime = block["mime"].as_str();
            let attachment_id = block["attachment_id"].as_str().filter(|id| !id.is_empty());
            let image = match block["type"].as_str()? {
                "image" => true,
                "file" => mime?.starts_with("image/") && attachment_id.is_some(),
                _ => false,
            };
            image.then(|| {
                json!({
                    "attachment_id":attachment_id,"mime":mime.unwrap_or("image/png"),
                    "direction":direction,"entry_id":entry,"block_index":index
                })
            })
        })
        .collect();
    artifact_rows(json!({"session_id":session,"images":images}))
}

impl PanelRow {
    pub(super) fn detail(
        label: String,
        detail: String,
        body: String,
        entry: Option<String>,
    ) -> Self {
        Self {
            label,
            detail,
            body,
            entry,
            hunks: Vec::new(),
            session: None,
            side: false,
            image: None,
        }
    }
}

impl Browser {
    fn append_rows(&mut self, picker: &mut Picker, rows: Vec<PanelRow>) {
        for row in rows {
            picker.items.push(PickItem {
                label: row.label.clone(),
                detail: row.detail.clone(),
                value: self.rows.len().to_string(),
            });
            self.rows.push(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resuming_a_conversation_inherits_the_previous_turns_folder() {
        let meta = SessionMeta {
            metadata: json!({"fs_scope":{"root":"/B"}}),
            ..Default::default()
        };
        let mut request = json!({"session_id":"B","options":{"metadata":{"message_id":"m"}}});
        apply_session_options(&meta, false, &mut request);
        assert!(request.pointer("/options/metadata/fs_scope").is_none());
    }

    #[test]
    fn first_send_of_a_reopened_draft_uses_the_parked_folder_and_model() {
        let meta = SessionMeta {
            message_count: Some(0),
            metadata: json!({
                "fs_scope":{"root":"/B"},"tui_draft_agent":"reviewer","tui_draft_model":"provider::model"
            }),
            ..Default::default()
        };
        let mut request = json!({"session_id":"B","options":{"metadata":{"message_id":"m"}}});
        apply_session_options(&meta, true, &mut request);
        assert_eq!(
            request.pointer("/options/metadata/fs_scope/root"),
            Some(&json!("/B"))
        );
        assert_eq!(request["model"], "model");
        assert_eq!(request["options"]["agent"], "reviewer");
    }

    #[test]
    fn side_send_preserves_message_identity_and_uses_the_engines_locked_options() {
        let meta = SessionMeta {
            metadata: json!({"side_chat_of":"parent"}),
            ..Default::default()
        };
        let mut request = json!({"session_id":"side","provider":"p","model":"m","options":{
            "functions":{},"thinking_level":"high","metadata":{"session_id":"side","message_id":"send-1"}
        }});
        apply_session_options(&meta, false, &mut request);
        assert_eq!(
            request,
            json!({"session_id":"side","options":{"metadata":{"session_id":"side","message_id":"send-1"}}})
        );
    }

    #[test]
    fn artifacts_retain_the_source_entry_and_checks() {
        let rows=artifact_rows(json!({"session_id":"A","pull_requests":[
            {"repo":"owner/repo","number":9,"state":"open","checks":"failing","entry_id":"e","url":"https://example.org/pr/9"}
        ],"side_chats":[{"title":"Question","session_id":"side"}]})).unwrap();
        assert_eq!(rows[0].entry.as_deref(), Some("e"));
        assert!(rows[0].detail.contains("failing"));
        assert!(rows[0].body.contains("https://example.org/pr/9"));
        assert_eq!(rows[1].session.as_deref(), Some("side"));
    }

    #[test]
    fn a_messages_images_come_from_its_own_blocks() {
        let range = json!({"messages":[{"entry_id":"e","message":{"role":"user","content":[
            {"type":"text","text":"see both"},
            {"type":"image","mime":"image/png","attachment_id":"a1"},
            {"type":"image","mime":"image/jpeg"},
            {"type":"file","name":"shot.png","mime":"image/png","attachment_id":"a2"},
            {"type":"file","name":"shot.png","mime":"image/png"},
            {"type":"file","name":"notes.txt","mime":"text/plain","attachment_id":"a3"}
        ]}}]});
        let rows = message_image_rows("s", "e", &range).unwrap();
        let sources: Vec<String> = rows.iter().map(|row| format!("{:?}", row.image)).collect();
        assert_eq!(
            sources,
            [
                r#"Some(Attachment("a1"))"#,
                r#"Some(Block { entry: "e", index: 2 })"#,
                r#"Some(Attachment("a2"))"#,
            ]
        );
    }

    #[test]
    fn ranked_search_results_survive_a_typo_in_the_query() {
        let mut picker = Picker::new(
            "Sessions",
            Purpose::Session,
            vec![PickItem {
                label: "Connection".into(),
                detail: "socket timeout".into(),
                value: "s".into(),
            }],
        );
        picker.query = "timout".into();
        assert_eq!(picker.chosen().unwrap().value, "s");
    }

    #[test]
    fn a_hit_by_pull_request_or_branch_is_not_called_a_title_match() {
        let reason = |field: &str, found: Value| {
            let mut hit = json!({"session_id": "s", "title": "Till"});
            hit[field] = found;
            serde_json::from_value::<Hit>(hit).unwrap().reason()
        };
        let created = json!({"repo": "acme/shop", "number": 12, "url": "u", "source": "created"});
        assert_eq!(reason("pull_request", created), "acme/shop#12");
        assert_eq!(reason("branch", json!("feat/login-fix")), "feat/login-fix");
        assert_eq!(reason("branch", Value::Null), "Title match");
    }

    #[test]
    fn an_empty_search_still_reports_archived_matches() {
        let hits: Hits =
            serde_json::from_value(json!({"results": [], "archived_matches": 2})).unwrap();
        assert_eq!(
            hits.status(true, 0),
            "No matching conversations · archived chats match too"
        );
        let old: Hits = serde_json::from_value(json!({"results": []})).unwrap();
        assert_eq!(old.status(true, 0), "No matching conversations");
    }

    #[test]
    fn a_full_reply_of_side_chats_only_asks_to_refine_the_search() {
        assert_eq!(
            (
                search_status(true, 0, SEARCH_LIMIT),
                search_status(true, 0, 12),
                search_status(true, 1, SEARCH_LIMIT),
            ),
            (
                "No matching conversations among the 100 best hits; refine the search",
                "No matching conversations",
                "Enter opens matching message · L/→ sub-agents · Esc closes",
            )
        );
    }
}
