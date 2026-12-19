//! Model onboarding owns its dialogs and requests, never the chat draft.
mod setup;

use super::*;
use crate::event::Outcome;

#[derive(Debug, Default)]
pub(crate) struct Catalog {
    pub models: Vec<ModelInfo>,
    pub providers: Vec<ProviderInfo>,
}

impl Catalog {
    fn provider(&self, id: &str) -> Option<&ProviderInfo> {
        self.providers.iter().find(|p| p.id == id)
    }

    /// The provider is running and holds its credential, or needs none.
    fn authenticated(p: &ProviderInfo) -> bool {
        p.available && (p.configured || p.credential_env_var.is_none())
    }

    fn usable(&self, p: &ProviderInfo) -> bool {
        Self::authenticated(p) && self.models.iter().any(|m| m.provider == p.id)
    }

    /// Whether a message pinned to `model` (`provider::model`) may go out
    /// although the catalog lists no usable model. The router takes an
    /// explicit provider that is registered and available without looking
    /// the model up in its catalog, so an empty or partial listing must not
    /// hold the message back; a provider that is down, unknown or without
    /// its credential still needs onboarding.
    pub(super) fn accepts_pinned(&self, model: Option<&str>) -> bool {
        model
            .and_then(|key| key.split_once("::"))
            .and_then(|(provider, _)| self.provider(provider))
            .is_some_and(Self::authenticated)
    }

    pub(super) fn has_usable_model(&self) -> bool {
        self.providers.iter().any(|p| self.usable(p))
    }

    pub(super) fn default_model(&self) -> Option<(String, String)> {
        self.providers
            .iter()
            .filter(|p| self.usable(p))
            .find_map(|p| {
                let id = p.default_model.as_ref()?;
                self.models
                    .iter()
                    .any(|m| m.provider == p.id && &m.id == id)
                    .then(|| (p.id.clone(), id.clone()))
            })
    }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Status {
    #[default]
    Checking,
    Ready,
    Missing,
    Unavailable,
}

#[derive(Default)]
pub(crate) struct Connection {
    pub(super) catalog: Catalog,
    pub status: Status,
    pub(super) dismissed: bool,
    pub(super) refresh_due: Option<Instant>,
    generation: u64,
    reading: bool,
    setup: Option<(u64, String, Stage)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Install,
    Connect,
}

enum Request {
    Install,
    Connect(Option<(String, String)>),
}

pub(crate) enum Dialog {
    Reading,
    Working(String, Stage),
    Install(String),
    SignIn {
        provider: String,
        command: &'static str,
    },
    Key {
        provider: String,
        input: String,
        configured: bool,
    },
    Error {
        message: String,
        retry_provider: Option<String>,
    },
}

// These provider workers can be added to an empty project. Registered providers
// (including custom ones) supply their own names and credential declarations.
const RECIPES: &[(&str, &str, Option<&str>)] = &[
    ("claude-code", "Claude Code", None),
    ("openai-codex", "Codex", None),
    ("anthropic", "Anthropic", Some("ANTHROPIC_API_KEY")),
    ("openai", "OpenAI", Some("OPENAI_API_KEY")),
    ("llamacpp", "llama.cpp (local server)", None),
    ("zai", "Z.AI", Some("ZAI_API_KEY")),
    ("openrouter", "OpenRouter", Some("OPENROUTER_API_KEY")),
    ("deepseek", "DeepSeek", Some("DEEPSEEK_API_KEY")),
    ("xai", "xAI", Some("XAI_API_KEY")),
];

fn recipe(id: &str) -> Option<&'static (&'static str, &'static str, Option<&'static str>)> {
    RECIPES.iter().find(|(p, _, _)| *p == id)
}

impl App {
    pub(crate) fn onboarding_card_visible(&self) -> bool {
        self.connection.status != Status::Ready
            && !self.connection.dismissed
            && self.view == View::Chat
            && self.aside_parent.is_none()
            && self.ask.is_none()
            && self.current_approvals().is_empty()
            && self.field.on_draft()
    }

    pub(super) fn load_model_catalog(&mut self, connect: bool) {
        if self.connection.setup.is_some() {
            self.connection.refresh_due = Some(Instant::now());
            return;
        }
        self.connection.generation += 1;
        let ticket = self.connection.generation;
        self.connection.reading = true;
        self.connection.refresh_due = None;
        let engine = self.engine.clone();
        self.spawn(async move {
            let (result, logins) = tokio::join!(setup::catalog(&engine), async {
                if connect {
                    setup::signed_in(&engine).await
                } else {
                    Vec::new()
                }
            });
            Reply::Catalog {
                ticket,
                result: result.map_err(err),
                logins,
            }
        });
    }

    pub(super) fn tick_connection(&mut self) {
        if self
            .connection
            .refresh_due
            .is_some_and(|t| Instant::now() >= t)
            && !self.connection.reading
            && self.connection.setup.is_none()
            && !matches!(self.popup, Some(Popup::Connect(Dialog::Reading)))
        {
            self.load_model_catalog(false);
        }
    }

    pub(super) fn ensure_model_ready(&mut self) -> bool {
        match self.connection.status {
            Status::Ready => return true,
            Status::Missing
                if self
                    .connection
                    .catalog
                    .accepts_pinned(self.model.as_deref()) =>
            {
                return true;
            }
            Status::Missing => self.open_connect(),
            Status::Unavailable => {
                self.connection.dismissed = false;
                self.connection.status = Status::Checking;
                self.load_model_catalog(false);
            }
            Status::Checking => self.notify(
                "Checking models. Your draft is ready to send when the check finishes.",
                Tone::Info,
            ),
        }
        false
    }

    pub(super) fn open_connect(&mut self) {
        if self.aside_parent.is_some() {
            self.notify(
                "Use :connect in the parent chat (F3 switches panes)",
                Tone::Info,
            );
            return;
        }
        self.suggest = None;
        self.connection.dismissed = true;
        if let Some((_, id, stage)) = &self.connection.setup {
            self.popup = Some(Popup::Connect(Dialog::Working(id.clone(), *stage)));
        } else {
            self.popup = Some(Popup::Connect(Dialog::Reading));
            self.load_model_catalog(true);
        }
    }

    fn apply_catalog(&mut self, catalog: Catalog) {
        self.connection.status = if catalog.has_usable_model() {
            Status::Ready
        } else {
            Status::Missing
        };
        self.connection.catalog = catalog;
    }

    pub(super) fn catalog_reply(
        &mut self,
        ticket: u64,
        result: Outcome<Catalog>,
        logins: Vec<String>,
    ) {
        if ticket != self.connection.generation {
            return;
        }
        self.connection.reading = false;
        let choosing = matches!(self.popup, Some(Popup::Connect(Dialog::Reading)));
        match result {
            Ok(catalog) => {
                self.apply_catalog(catalog);
                if choosing {
                    self.pick_provider(&logins);
                }
            }
            Err(_) => {
                self.connection.status = Status::Unavailable;
                if choosing {
                    self.popup = Some(Popup::Connect(Dialog::Error {
                        message:
                            "Could not read the model catalog. Check the engine and llm-router."
                                .into(),
                        retry_provider: None,
                    }));
                }
            }
        }
    }

    fn pick_provider(&mut self, logins: &[String]) {
        let catalog = &self.connection.catalog;
        let mut ids: Vec<&str> = catalog.providers.iter().map(|p| p.id.as_str()).collect();
        ids.extend(
            RECIPES
                .iter()
                .map(|r| r.0)
                .filter(|id| catalog.provider(id).is_none()),
        );
        let mut rows = Vec::new();
        for id in ids {
            let p = catalog.provider(id);
            let known = recipe(id);
            let title = p
                .map(|p| p.display_name.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| known.map(|r| r.1))
                .unwrap_or(id);
            let ready = p.is_some_and(|p| catalog.usable(p));
            let login = logins.iter().any(|s| s == id);
            let key = p
                .map(|p| p.credential_env_var.is_some())
                .unwrap_or_else(|| known.is_some_and(|r| r.2.is_some()));
            let detail = if ready {
                "Ready"
            } else if login {
                "Signed in on engine host"
            } else if key {
                "API key"
            } else {
                "Provider sign-in or local runtime"
            };
            rows.push((
                !ready,
                !login,
                PickItem {
                    value: id.into(),
                    label: title.into(),
                    detail: detail.into(),
                },
            ));
        }
        rows.sort_by(|a, b| (a.0, a.1, &a.2.label).cmp(&(b.0, b.1, &b.2.label)));
        self.popup = Some(Popup::Picker(Picker::new(
            "Connect a provider",
            Purpose::Provider,
            rows.into_iter().map(|r| r.2).collect(),
        )));
    }

    pub(super) fn choose_provider(&mut self, id: &str) {
        let p = self.connection.catalog.provider(id);
        if p.is_some_and(|p| self.connection.catalog.usable(p)) {
            self.pick_connected_model(Some(id));
            return;
        }
        self.configure_provider(id);
    }

    fn configure_provider(&mut self, id: &str) {
        let p = self.connection.catalog.provider(id);
        let install = !p.is_some_and(|p| p.available);
        if install && recipe(id).is_none() {
            self.popup = Some(Popup::Connect(Dialog::Error {
                message: format!("Start the {id} provider on the engine, then retry."),
                retry_provider: None,
            }));
        } else if install {
            self.popup = Some(Popup::Connect(Dialog::Install(id.into())));
        } else if let Some(command) = match id {
            "openai-codex" => Some("codex login"),
            "claude-code" => Some("claude auth login"),
            _ => None,
        } {
            self.popup = Some(Popup::Connect(Dialog::SignIn {
                provider: id.into(),
                command,
            }));
        } else if self.key_name(id).is_some() {
            self.popup = Some(Popup::Connect(Dialog::Key {
                provider: id.into(),
                input: String::new(),
                configured: p.is_some_and(|p| p.configured),
            }));
        } else {
            self.start_setup(id.into(), Request::Connect(None));
        }
    }

    fn key_name(&self, id: &str) -> Option<&str> {
        match self.connection.catalog.provider(id) {
            Some(p) => p.credential_env_var.as_deref(),
            None => recipe(id).and_then(|r| r.2),
        }
    }

    pub(super) fn connect_key(&mut self, mut dialog: Dialog, key: &KeyEvent) {
        if key.code == KeyCode::Esc {
            return;
        }
        match (&mut dialog, key.code) {
            (
                Dialog::Key {
                    provider, input, ..
                },
                KeyCode::Enter,
            ) if !input.trim().is_empty() => {
                if let Some(name) = self.key_name(provider).map(str::to_owned) {
                    self.start_setup(
                        std::mem::take(provider),
                        Request::Connect(Some((name, std::mem::take(input)))),
                    );
                }
                return;
            }
            (
                Dialog::Key {
                    provider,
                    configured: true,
                    ..
                },
                KeyCode::Enter,
            ) => {
                self.start_setup(std::mem::take(provider), Request::Connect(None));
                return;
            }
            (Dialog::Key { input, .. }, KeyCode::Backspace) => {
                input.pop();
            }
            (Dialog::Key { input, .. }, KeyCode::Char('u'))
                if key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                input.clear()
            }
            (Dialog::Key { input, .. }, KeyCode::Char(c))
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !c.is_control() =>
            {
                input.push(c)
            }
            (Dialog::Install(id), KeyCode::Enter) => {
                self.start_setup(std::mem::take(id), Request::Install);
                return;
            }
            (Dialog::SignIn { provider, .. }, KeyCode::Enter) => {
                self.start_setup(std::mem::take(provider), Request::Connect(None));
                return;
            }
            (Dialog::Error { retry_provider, .. }, KeyCode::Enter) => {
                if let Some(id) = retry_provider {
                    self.configure_provider(id);
                } else {
                    self.open_connect();
                }
                return;
            }
            _ => {}
        }
        self.popup = Some(Popup::Connect(dialog));
    }

    fn start_setup(&mut self, id: String, request: Request) {
        let stage = match request {
            Request::Install => Stage::Install,
            Request::Connect(_) => Stage::Connect,
        };
        self.connection.generation += 1;
        let ticket = self.connection.generation;
        self.connection.reading = false;
        self.connection.setup = Some((ticket, id.clone(), stage));
        self.popup = Some(Popup::Connect(Dialog::Working(id.clone(), stage)));
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = match request {
                Request::Install => setup::install(&engine, &id).await,
                Request::Connect(key) => setup::connect(&engine, &id, key).await,
            };
            Reply::Connected {
                ticket,
                provider: id,
                result: result.map_err(err),
            }
        });
    }

    pub(super) fn connected_reply(&mut self, ticket: u64, id: &str, result: Outcome<Catalog>) {
        let Some(&(pending, _, stage)) = self.connection.setup.as_ref() else {
            return;
        };
        if pending != ticket {
            return;
        }
        self.connection.setup = None;
        let visible = matches!(&self.popup, Some(Popup::Connect(Dialog::Working(p, _))) if p == id);
        match result {
            Ok(catalog) => {
                self.apply_catalog(catalog);
                if stage == Stage::Install && visible {
                    self.choose_provider(id);
                } else if stage == Stage::Install {
                    self.notify(
                        format!("{id} installed. Use :connect to finish setup."),
                        Tone::Info,
                    );
                } else if visible {
                    self.pick_connected_model(Some(id));
                } else {
                    self.notify(
                        format!("{id} connected. Use :model to choose a model."),
                        Tone::Info,
                    );
                }
            }
            Err(message) => {
                if visible {
                    self.popup = Some(Popup::Connect(Dialog::Error {
                        message,
                        retry_provider: Some(id.to_owned()),
                    }));
                } else {
                    self.notify(message, Tone::Warn);
                }
                self.load_model_catalog(false);
            }
        }
    }

    pub(super) fn pick_connected_model(&mut self, only: Option<&str>) {
        let catalog = &self.connection.catalog;
        let mut models: Vec<_> = catalog
            .models
            .iter()
            .filter_map(|m| {
                let p = catalog.provider(&m.provider)?;
                (p.available
                    && (p.configured || p.credential_env_var.is_none())
                    && only.is_none_or(|id| id == p.id))
                .then_some((m, p))
            })
            .collect();
        models.sort_by_key(|(m, p)| (&p.id, p.default_model.as_deref() != Some(&m.id)));
        let items = models
            .into_iter()
            .map(|(m, p)| PickItem {
                label: m.label().into(),
                value: m.key(),
                detail: format!(
                    "{}{}{}",
                    p.id,
                    if p.default_model.as_deref() == Some(&m.id) {
                        " · default"
                    } else {
                        ""
                    },
                    m.context_window
                        .map(|n| format!(" · {} ctx", text::tokens(n)))
                        .unwrap_or_default()
                ),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new("Model", Purpose::Model, items)));
        if only.is_some() {
            self.view = View::Chat;
            self.focus_to(Focus::Composer);
            self.enter_insert();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let engine = Engine::offline(tx.clone());
        let writer = drafts::Writer::spawn(engine.clone());
        App::new(
            engine,
            tx,
            &Config {
                cwd: "/work".into(),
                session: None,
                model: None,
                agent: "default".into(),
                vim: true,
            },
            &writer,
        )
    }

    fn catalog() -> Catalog {
        Catalog {
            providers: serde_json::from_value(json!([
                {"id":"keyed","credential_env_var":"EXAMPLE_KEY","available":true},
                {"id":"offline","available":false,"configured":true},
                {"id":"local","available":true,"configured":false,"default_model":"large"}
            ]))
            .unwrap(),
            models: serde_json::from_value(json!([
                {"provider":"keyed","id":"advertised"}, {"provider":"offline","id":"cached"},
                {"provider":"local","id":"small"}, {"provider":"local","id":"large"}
            ]))
            .unwrap(),
        }
    }

    #[test]
    fn only_available_models_with_auth_or_self_auth_count() {
        let mut catalog = catalog();
        assert_eq!(
            catalog.default_model(),
            Some(("local".into(), "large".into()))
        );
        catalog.models.retain(|m| m.provider != "local");
        assert!(!catalog.has_usable_model());
        catalog.providers[0].configured = true;
        assert!(catalog.has_usable_model());
    }

    fn unlisted() -> Catalog {
        Catalog {
            providers: serde_json::from_value(json!([
                {"id":"local","available":true},
                {"id":"keyed","available":true,"credential_env_var":"EXAMPLE_KEY"},
                {"id":"offline","available":false}
            ]))
            .unwrap(),
            models: vec![],
        }
    }

    #[test]
    fn pinned_model_of_an_available_provider_goes_out_with_an_empty_catalog() {
        let catalog = unlisted();
        assert!(!catalog.has_usable_model());
        assert!(catalog.accepts_pinned(Some("local::unlisted")));
    }

    #[test]
    fn pinned_model_of_an_unavailable_or_unknown_provider_still_needs_onboarding() {
        let catalog = unlisted();
        assert!(!catalog.accepts_pinned(Some("offline::cached")));
        assert!(!catalog.accepts_pinned(Some("missing::model")));
        assert!(!catalog.accepts_pinned(Some("keyed::advertised")));
    }

    #[test]
    fn no_pinned_model_and_nothing_listed_still_needs_onboarding() {
        let catalog = unlisted();
        assert!(!catalog.accepts_pinned(None));
        assert!(!catalog.accepts_pinned(Some("no-provider-part")));
    }

    #[test]
    fn listed_model_is_usable_without_a_pinned_one() {
        assert!(catalog().has_usable_model());
    }

    #[tokio::test]
    async fn pinned_model_is_not_held_back_by_an_incomplete_catalog() {
        let mut app = app();
        app.apply_catalog(unlisted());
        assert!(app.connection.status == Status::Missing);
        app.model = Some("local::unlisted".into());
        assert!(app.ensure_model_ready());
        assert!(app.popup.is_none());

        app.model = Some("offline::cached".into());
        assert!(!app.ensure_model_ready());
        assert!(matches!(app.popup, Some(Popup::Connect(Dialog::Reading))));
    }

    #[tokio::test]
    async fn connecting_keeps_the_draft_and_preselects_the_provider_default() {
        let mut app = app();
        app.apply_catalog(Catalog::default());
        app.composer.set("Review this change");
        app.submit();
        assert!(matches!(app.popup, Some(Popup::Connect(Dialog::Reading))));
        assert!(app.history.is_empty());
        let ticket = app.connection.generation;
        app.catalog_reply(ticket, Ok(catalog()), vec![]);
        app.choose(Purpose::Provider, "local".into());
        let Some(Popup::Picker(p)) = app.popup.take() else {
            panic!("expected model picker")
        };
        assert_eq!(p.items.len(), 2);
        let model = p.chosen().unwrap().value.clone();
        assert_eq!(model, "local::large");
        app.choose(p.purpose, model);
        assert_eq!(app.composer.text(), "Review this change");
        assert_eq!(app.focus, Focus::Composer);
        assert_eq!(app.model.as_deref(), Some("local::large"));
        assert!(app.current.is_none());
    }

    #[tokio::test]
    async fn first_provider_is_installed_before_requesting_an_api_key() {
        let mut app = app();
        app.apply_catalog(Catalog::default());
        app.composer.set("Keep my draft");
        app.choose_provider("openrouter");
        assert!(
            matches!(&app.popup, Some(Popup::Connect(Dialog::Install(id))) if id == "openrouter")
        );
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.connection.setup.is_none());

        app.choose_provider("openrouter");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            &app.popup,
            Some(Popup::Connect(Dialog::Working(_, Stage::Install)))
        ));
        let installed = Catalog {
            providers: serde_json::from_value(json!([{
                "id":"openrouter","available":true,"credential_env_var":"OPENROUTER_API_KEY"
            }]))
            .unwrap(),
            models: vec![],
        };
        app.connected_reply(app.connection.generation, "openrouter", Ok(installed));
        assert!(
            matches!(&app.popup, Some(Popup::Connect(Dialog::Key { provider, .. })) if provider == "openrouter")
        );
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.choose_provider("openrouter");
        assert!(matches!(
            app.popup,
            Some(Popup::Connect(Dialog::Key { .. }))
        ));
        assert_eq!(app.composer.text(), "Keep my draft");
    }

    #[tokio::test]
    async fn installed_cli_provider_offers_its_login_before_checking_models() {
        for (id, login) in [
            ("openai-codex", "codex login"),
            ("claude-code", "claude auth login"),
        ] {
            let mut app = app();
            app.choose_provider(id);
            app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            let installed = Catalog {
                providers: serde_json::from_value(json!([{"id":id,"available":true}])).unwrap(),
                models: vec![],
            };
            app.connected_reply(app.connection.generation, id, Ok(installed));
            assert!(
                matches!(&app.popup, Some(Popup::Connect(Dialog::SignIn { command, .. })) if *command == login)
            );
            app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(matches!(
                &app.popup,
                Some(Popup::Connect(Dialog::Working(_, Stage::Connect)))
            ));
        }
    }

    #[tokio::test]
    async fn secret_paste_is_masked_and_esc_discards_only_the_key() {
        let mut app = app();
        app.apply_catalog(catalog());
        app.composer.set("unsent message");
        app.choose_provider("keyed");
        app.on_paste("test-only-credential");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = buffer
            .area
            .positions()
            .map(|p| buffer[p].symbol())
            .collect();
        assert!(screen.contains("••••"));
        assert!(!screen.contains("test-only-credential"));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.popup.is_none());
        assert!(app.history.is_empty());
        assert_eq!(app.composer.text(), "unsent message");
    }

    #[tokio::test]
    async fn stale_and_failed_reads_never_become_an_empty_catalog() {
        let mut app = app();
        app.load_model_catalog(false);
        let first = app.connection.generation;
        app.open_connect();
        let second = app.connection.generation;
        app.catalog_reply(first, Ok(Catalog::default()), vec![]);
        assert!(app.connection.status == Status::Checking);
        app.catalog_reply(second, Err("router offline".into()), vec![]);
        assert!(app.connection.status == Status::Unavailable);
        assert!(matches!(
            app.popup,
            Some(Popup::Connect(Dialog::Error { .. }))
        ));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.composer.set("keep this");
        app.submit();
        assert!(app.connection.status == Status::Checking);
        assert!(app.popup.is_none());
        assert_eq!(app.composer.text(), "keep this");
        app.catalog_reply(app.connection.generation, Ok(catalog()), vec![]);
        assert!(app.connection.status == Status::Ready);
        assert!(app.popup.is_none());
    }
}
