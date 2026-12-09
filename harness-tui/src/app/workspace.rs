//! Two independent conversations on one engine connection. Each pane owns
//! its composer, transcript subscriptions and reply channel.
use super::drafts::Writer;
use super::pending::{self, Pending};
use super::preview::Preview;
use super::{App, Config, Popup, Tone};
use crate::engine::Engine;
use crate::event::{AppEvent, Reply, Topic};
use crate::ui::Highlight;
use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::Rect;
use tokio::sync::mpsc::UnboundedSender;

pub(super) enum PaneRequest {
    Review {
        parent: String,
        id: String,
        draft: String,
    },
    Side {
        parent: String,
        id: String,
    },
    Main {
        id: Option<String>,
        entry: Option<String>,
    },
    Return {
        parent: String,
        summary: Option<String>,
    },
}

pub(crate) struct Workspace {
    pub main: App,
    side: Option<App>,
    side_focus: bool,
    side_area: Rect,
    divider_light: Highlight,
    side_tx: UnboundedSender<AppEvent>,
    config: Config,
    /// One draft queue for both panes: a conversation's draft reads and
    /// writes keep their order whichever pane issues them.
    drafts: Writer,
}

impl Workspace {
    pub fn new(
        engine: Engine,
        main_tx: UnboundedSender<AppEvent>,
        side_tx: UnboundedSender<AppEvent>,
        config: &Config,
    ) -> Self {
        let drafts =
            Writer::spawn(engine.clone()).with_pending(Pending::open(pending::default_path()));
        let mut main = App::new(engine, main_tx, config, &drafts);
        let warning = drafts.pending().take_warning();
        if let Some(warning) = warning {
            main.notify(warning, Tone::Warn);
        }
        Self {
            main,
            drafts,
            side: None,
            side_focus: false,
            side_area: Rect::default(),
            divider_light: Highlight::Off,
            side_tx,
            config: config.clone(),
        }
    }

    pub fn active(&self) -> &App {
        self.side
            .as_ref()
            .filter(|_| self.side_focus)
            .unwrap_or(&self.main)
    }

    pub fn take_demo_request(&mut self) -> bool {
        std::mem::take(&mut self.active_mut().demo_requested)
    }

    fn active_mut(&mut self) -> &mut App {
        self.side
            .as_mut()
            .filter(|_| self.side_focus)
            .unwrap_or(&mut self.main)
    }

    fn attached(&self) -> bool {
        self.side.as_ref().is_some_and(|s| s.aside_parent.is_some())
    }

    fn attach(&mut self, parent: String, id: String) {
        if id == parent
            || self.main.sessions.is_deleted(&id)
            || self.main.sessions.is_deleted(&parent)
        {
            return;
        }
        if self.main.current.as_deref() != Some(&parent) {
            self.main.enter_session(parent.clone());
        }
        let side = self.side.get_or_insert_with(|| {
            let mut app = App::new(
                self.main.engine.clone(),
                self.side_tx.clone(),
                &self.config,
                &self.drafts,
            );
            app.load_catalogs();
            app.copy_sessions(&self.main);
            app
        });
        side.graphics = self.main.graphics;
        side.aside_parent = Some(parent);
        if side.current.as_deref() != Some(&id) {
            side.enter_session(id);
            side.enter_insert();
            self.divider_light = Highlight::Pending;
        }
        self.side_focus = true;
    }

    fn detach(&mut self) {
        if let Some(side) = self.side.as_mut()
            && side.aside_parent.take().is_some()
        {
            side.new_chat();
            side.command_line = None;
            side.pending.clear();
        }
        self.side_focus = false;
        self.divider_light = Highlight::Off;
    }

    fn reconcile(&mut self) {
        if self
            .side
            .as_mut()
            .is_some_and(|s| std::mem::take(&mut s.sessions_again))
        {
            self.main.refresh_sessions_soon();
        }
        let request = self
            .main
            .pane_request
            .take()
            .or_else(|| self.side.as_mut().and_then(|s| s.pane_request.take()));
        match request {
            Some(PaneRequest::Review { parent, id, draft }) => {
                self.attach(parent, id.clone());
                if let Some(side) = self
                    .side
                    .as_mut()
                    .filter(|s| s.current.as_ref() == Some(&id))
                {
                    side.append_summary(draft);
                }
            }
            Some(PaneRequest::Side { parent, id }) => self.attach(parent, id),
            Some(PaneRequest::Main { id, entry }) => {
                let back = self.side.as_mut().and_then(|s| s.worker_return.take());
                self.detach();
                if let Some(id) = id {
                    self.main.open_session(id);
                    self.main.worker_return = back;
                    if let Some(entry) = entry {
                        self.main.jump_here(entry);
                    }
                } else {
                    self.main.new_chat();
                }
            }
            Some(PaneRequest::Return { parent, summary }) => {
                self.detach();
                self.main.open_session(parent);
                self.main.refresh_sessions_soon();
                if let Some(summary) = summary {
                    self.main.append_summary(summary);
                }
            }
            None => {
                // Also recognize a side chat opened by an explicit session id
                // before the first list or metadata read finished.
                if let Some(meta) = self.main.current_meta()
                    && let Some(parent) = meta.side_parent()
                {
                    self.attach(parent.to_owned(), meta.session_id.clone());
                } else if self.attached()
                    && self.side.as_ref().and_then(|s| s.aside_parent.as_ref())
                        != self.main.current.as_ref()
                {
                    self.detach();
                }
            }
        }
    }

    pub fn handle_side(&mut self, event: AppEvent) {
        if let Some(side) = &mut self.side {
            side.handle(event);
        }
        self.reconcile();
    }

    pub fn handle(&mut self, event: AppEvent) {
        match event {
            AppEvent::Input(Event::Key(key)) if key.code == KeyCode::F(3) && self.attached() => {
                if key.kind == KeyEventKind::Press
                    && matches!(self.active().popup, None | Some(Popup::Review { .. }))
                {
                    self.side_focus = !self.side_focus;
                }
            }
            AppEvent::Input(Event::Mouse(mouse))
                if self.attached() && self.active().popup.is_none() =>
            {
                let on_side = self.side_area.contains((mouse.column, mouse.row).into());
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    self.side_focus = on_side;
                }
                if on_side && let Some(side) = &mut self.side {
                    side.on_mouse(mouse);
                } else {
                    self.main.on_mouse(mouse);
                }
            }
            AppEvent::Input(_) => self.active_mut().handle(event),
            AppEvent::Engine(
                topic @ (Topic::MessageAdded
                | Topic::MessageUpdated
                | Topic::MessageQueued
                | Topic::ObserversChanged),
                value,
            ) => {
                let session = value["session_id"].as_str();
                if let Some(side) = self
                    .side
                    .as_mut()
                    .filter(|s| s.current.is_some() && s.current.as_deref() == session)
                {
                    side.handle(AppEvent::Engine(topic, value));
                } else {
                    self.main.handle(AppEvent::Engine(topic, value));
                }
            }
            AppEvent::Engine(topic, value) => {
                if let Some(side) = &mut self.side {
                    side.handle(AppEvent::Engine(topic, value.clone()));
                }
                self.main.handle(AppEvent::Engine(topic, value));
            }
            AppEvent::Reply(Reply::Sessions { epoch, result }) => {
                let loaded = result.is_ok();
                self.main
                    .handle(AppEvent::Reply(Reply::Sessions { epoch, result }));
                if loaded && let Some(side) = &mut self.side {
                    side.copy_sessions(&self.main);
                }
            }
            AppEvent::Tick => {
                self.main.handle(AppEvent::Tick);
                if let Some(side) = &mut self.side {
                    side.handle(AppEvent::Tick);
                }
            }
            AppEvent::KittyGraphics => {
                self.main.handle(AppEvent::KittyGraphics);
                if let Some(side) = &mut self.side {
                    // The side shares the main pane's capability, and a
                    // preview there may be waiting for it too.
                    side.graphics = self.main.graphics;
                    side.handle(AppEvent::KittyGraphics);
                }
            }
            _ => self.main.handle(event),
        }
        self.reconcile();
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>) {
        self.main.sync();
        if let Some(side) = self.side.as_mut().filter(|s| s.aside_parent.is_some()) {
            side.sync();
            self.side_area = crate::ui::draw_split(
                frame,
                &mut self.main,
                side,
                self.side_focus,
                &mut self.divider_light,
            );
        } else {
            crate::ui::draw(frame, &mut self.main);
        }
    }

    pub fn animating_transition(&self) -> bool {
        self.divider_light.playing()
            || self.active().summary_light.playing()
            || matches!(&self.active().popup, Some(Popup::Picker(p)) if p.purpose == super::Purpose::Command && p.opened.elapsed().as_millis() < 220)
    }

    /// The terminal released the placeholder pixels while a preview may stay
    /// open (the focused pane changed): one kept open in either pane sends
    /// them again when shown.
    pub fn pixels_released(&mut self) {
        for app in std::iter::once(&mut self.main).chain(self.side.as_mut()) {
            if let Some(Popup::Detail {
                preview: Some(Preview::Ready(_, picture)),
                ..
            }) = &mut app.popup
            {
                picture.pixels_released();
            }
        }
    }

    /// Quitting: what fails from now on, in either pane, is kept as a draft.
    pub fn begin_quit(&mut self) {
        self.main.begin_quit();
        if let Some(side) = &mut self.side {
            side.begin_quit();
        }
    }

    /// A message of either pane is still on its way.
    pub fn sending(&self) -> bool {
        self.main.sending() || self.side.as_ref().is_some_and(App::sending)
    }

    pub async fn flush_drafts(&mut self) -> anyhow::Result<()> {
        let main = self.main.flush_drafts().await;
        if let Some(side) = &mut self.side {
            side.flush_drafts().await?;
        }
        main
    }
}

impl App {
    fn copy_sessions(&mut self, main: &App) {
        self.sessions.clone_from(&main.sessions);
        self.workers.clone_from(&main.workers);
        self.sessions_loaded = main.sessions_loaded;
        self.refresh_session_picker();
    }
}
