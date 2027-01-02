//! Short texts written by a small model: `router::title`, `router::draft` and
//! `router::kinds`, and what it says about a goal: `router::goal-check`.
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use serde_json::Value;

pub mod ask;
pub mod config;
pub mod draft;
pub mod draft_prompt;
pub mod error;
pub mod everyday;
#[cfg(test)]
mod fake_router;
pub mod goal_check;
pub mod goal_check_prompt;
pub mod kinds;
pub mod prompt;
pub mod router;
pub mod title;
pub mod title_prompt;
pub mod usage;

pub use config::WritingConfig;

use crate::config::state::{ConfigCell, snapshot};
use draft::DraftResponse;
use error::WritingError;
use goal_check::GoalCheckResponse;
use kinds::{KindsRequest, KindsResponse, PlacesRequest, PlacesResponse, Registry};
use router::Router;
use title::TitleResponse;

/// A setting that was never valid. It may say who must not get a text, so
/// nobody gets one.
fn valid<T>(setting: &Result<T, String>) -> Result<&T, WritingError> {
    let invalid = |why| WritingError::NoModel(format!("the router's settings are invalid: {why}"));
    setting.as_ref().map_err(invalid)
}

// Title, draft and goal check take a raw `Value`: serde's message for a wrong call quotes
// the value, which can be the text.
pub fn make_title<R: Router + 'static>(
    router: Arc<R>,
    config: ConfigCell,
) -> impl Fn(Value) -> BoxFuture<'static, Result<TitleResponse, Error>> + Send + Sync + 'static {
    move |payload: Value| {
        let (router, config) = (router.clone(), snapshot(&config));
        Box::pin(async move {
            let request = title::parse(payload)?;
            let settings = config.settings();
            let (writing, small) = (valid(&settings.writing)?, valid(&settings.small_models)?);
            let written = title::write(&*router, writing, small, &request, now_ms()).await?;
            tracing::info!(kind = %request.kind, model = %written.model, "wrote a title");
            Ok(written)
        })
    }
}

pub fn make_draft<R: Router + 'static>(
    router: Arc<R>,
    kinds: Arc<Registry>,
    config: ConfigCell,
) -> impl Fn(Value) -> BoxFuture<'static, Result<DraftResponse, Error>> + Send + Sync + 'static {
    move |payload: Value| {
        let (router, kinds, config) = (router.clone(), kinds.clone(), snapshot(&config));
        Box::pin(async move {
            let request = draft::parse(payload)?;
            let settings = config.settings();
            let (writing, small) = (valid(&settings.writing)?, valid(&settings.small_models)?);
            let written =
                draft::write(&*router, &kinds, writing, small, &request, now_ms()).await?;
            tracing::info!(kind = %request.kind, model = %written.model, "wrote a draft");
            Ok(written)
        })
    }
}

pub fn make_goal_check<R: Router + 'static>(
    router: Arc<R>,
    config: ConfigCell,
) -> impl Fn(Value) -> BoxFuture<'static, Result<GoalCheckResponse, Error>> + Send + Sync + 'static
{
    move |payload: Value| {
        let (router, config) = (router.clone(), snapshot(&config));
        Box::pin(async move {
            let request = goal_check::parse(payload)?;
            let settings = config.settings();
            let (writing, small) = (valid(&settings.writing)?, valid(&settings.small_models)?);
            let checked = goal_check::run(&*router, writing, small, &request, now_ms()).await?;
            tracing::info!(met = ?checked.met, model = %checked.model, "checked a goal");
            Ok(checked)
        })
    }
}

/// Names and whether a style is set. The settings themselves stay here.
pub fn make_places(
    config: ConfigCell,
) -> impl Fn(PlacesRequest) -> BoxFuture<'static, Result<PlacesResponse, Error>> + Send + Sync + 'static
{
    move |_: PlacesRequest| {
        let config = snapshot(&config);
        Box::pin(async move {
            let settings = config.settings();
            let writing = valid(&settings.writing)?;
            // Style is independent of the kind.
            let has_style = |scope: &[String]| writing.rules("", scope).has_style();
            Ok(PlacesResponse {
                scopes: writing.scopes.keys().cloned().collect(),
                has_style: has_style(&[]),
                scope_has_style: writing
                    .scopes
                    .keys()
                    .map(|name| (name.clone(), has_style(std::slice::from_ref(name))))
                    .collect(),
            })
        })
    }
}

pub fn make_kinds<R: Router + 'static>(
    router: Arc<R>,
    kinds: Arc<Registry>,
    config: ConfigCell,
) -> impl Fn(KindsRequest) -> BoxFuture<'static, Result<KindsResponse, Error>> + Send + Sync + 'static
{
    move |request: KindsRequest| {
        let (router, kinds, config) = (router.clone(), kinds.clone(), snapshot(&config));
        Box::pin(async move {
            let settings = config.settings();
            let writing = valid(&settings.writing)?;
            // The kinds count without it; which models it names can't be told.
            let small = settings.small_models.as_deref().ok();
            let named = async {
                let models = ask::named_models(&*router, writing, small.unwrap_or_default()).await;
                match small {
                    Some(_) => models,
                    None => ask::Named {
                        lists: None,
                        ..models
                    },
                }
            };
            let (listed, models) = tokio::join!(kinds.shown(&*router), named);
            let scope = request.scope.unwrap_or_default();
            let small = small.unwrap_or_default();
            Ok(kinds::list(listed, writing, small, &scope, models))
        })
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::fake_router::{Fake, says};
    use super::*;
    use crate::config::state::{apply_config, new_config_cell};

    fn note() -> Value {
        json!({ "kind": "note", "text": "secret text", "instructions": "Be brief" })
    }

    #[tokio::test]
    async fn settings_that_were_never_valid_let_nobody_write() {
        for (entry, field) in [
            (json!({ "writing": { "models": "a::b" } }), "`models`"),
            (json!({ "writing": { "style": 3 } }), "writing.style"),
            (json!({ "small_models": "default" }), "small_models"),
        ] {
            let (router, config) = (Arc::new(Fake::new([])), new_config_cell(entry));
            let (kinds, checking) = (Arc::new(Registry::default()), config.clone());
            let titled = make_title(router.clone(), config.clone())(note()).await;
            let drafted = make_draft(router.clone(), kinds, config)(note()).await;
            let checked = make_goal_check(router.clone(), checking);
            let checked = checked(json!({ "goal": "secret text", "text": "Done" })).await;
            for error in [
                titled.unwrap_err(),
                drafted.unwrap_err(),
                checked.unwrap_err(),
            ] {
                assert_eq!(error.code(), Some("router/no_model"));
                let why = format!("{error:?}");
                assert!(why.contains(field) && !why.contains("secret"), "{why}");
            }
            assert!(router.asked().is_empty());
        }
    }

    #[tokio::test]
    async fn the_kinds_count_without_an_order_that_was_never_valid() {
        let config = new_config_cell(json!({
            "small_models": "default",
            "writing": { "model": "claude::claude-haiku-5-5" },
        }));
        let list = make_kinds(Arc::new(Fake::new([])), Arc::default(), config);
        let listed = list(KindsRequest { scope: None }).await.unwrap();
        assert_eq!(
            listed.chosen_model.as_deref(),
            Some("claude::claude-haiku-5-5")
        );
        assert_eq!(listed.automatic_model, None);
        // Who comes after the chosen one can't be told.
        assert!(
            listed
                .kinds
                .iter()
                .all(|kind| kind.running && kind.asks.is_none())
        );
    }

    #[tokio::test]
    async fn the_places_are_names_and_whether_you_can_rewrite_in_your_style() {
        let config = new_config_cell(json!({ "writing": { "scopes": {
            "repo:ada/app": { "style": "Short" },
            "channel:app": { "examples": ["Hi Ada"] },
            "project:p": { "never": ["indeed"] },
            "account:ada@example.com": { "model": "claude::claude-haiku-5-5" },
        } } }));
        let answer = make_places(config)(PlacesRequest {}).await.unwrap();
        assert_eq!(
            json!(answer),
            json!({
                "scopes": ["account:ada@example.com", "channel:app", "project:p", "repo:ada/app"],
                "has_style": false,
                "scope_has_style": {
                    "account:ada@example.com": false, "channel:app": true,
                    "project:p": true, "repo:ada/app": true,
                }
            })
        );
    }

    #[tokio::test]
    async fn personal_texts_stay_out_of_lists_titles_and_errors() {
        let marker = "private-marker";
        let writing = json!({
            "examples": [marker], "never": [marker],
            "scopes": { "project:p": { "style": " ", "examples": ["  "] } }
        });
        let config = new_config_cell(json!({ "writing": writing }));
        let router = Arc::new(Fake::new([
            says(r#"{"title":"A note"}"#),
            says("<draft>A note</draft>"),
            says(marker),
            says(marker),
        ]));
        let registry = Arc::new(Registry::default());
        let list = make_kinds(router.clone(), registry.clone(), config.clone());
        let places = make_places(config.clone())(PlacesRequest {}).await.unwrap();
        assert!(places.has_style && places.scope_has_style["project:p"]);
        let kinds = list(KindsRequest {
            scope: Some(vec!["project:p".into()]),
        })
        .await
        .unwrap();
        let title = make_title(router.clone(), config.clone())(note())
            .await
            .unwrap();
        let draft = make_draft(router.clone(), registry.clone(), config);
        let written = draft(note()).await.unwrap();
        for answer in [json!(places), json!(kinds), json!(title), json!(written)] {
            assert!(!answer.to_string().contains(marker));
        }
        assert!(!router.asked.lock().unwrap()[0].to_string().contains(marker));
        assert!(router.asked.lock().unwrap()[1].to_string().contains(marker));
        let bad = draft(note()).await.unwrap_err();
        assert_eq!(bad.code(), Some("router/bad_answer"));
        assert!(!format!("{bad:?}").contains(marker));

        for key in ["examples", "never"] {
            // A malformed list names what was expected.
            let invalid = json!({ "scopes": { "project:p": { key: marker } } });
            let config = new_config_cell(json!({ "writing": invalid }));
            let list = make_kinds(router.clone(), registry.clone(), config.clone());
            let places = make_places(config.clone());
            let title = make_title(router.clone(), config.clone());
            let draft = make_draft(router.clone(), registry.clone(), config);
            for error in [
                list(KindsRequest { scope: None }).await.unwrap_err(),
                places(PlacesRequest {}).await.unwrap_err(),
                title(note()).await.unwrap_err(),
                draft(note()).await.unwrap_err(),
            ] {
                assert_eq!(error.code(), Some("router/no_model"));
                assert!(!format!("{error:?}").contains(marker));
            }
        }
    }

    #[tokio::test]
    async fn an_invalid_change_leaves_the_last_valid_settings() {
        let answer = || says(r#"{"title":"Dentist call"}"#);
        let router = Arc::new(Fake::new([answer(), answer(), answer()]));
        let config = new_config_cell(json!({
            "small_models": [],
            "writing": { "model": "claude::claude-haiku-5-5" },
        }));
        let write = make_title(router.clone(), config.clone());
        write(note()).await.unwrap();
        for wrong in [
            json!({ "small_models": [], "writing": { "models": "codex::default" } }),
            json!({ "small_models": null, "writing": { "models": "codex::default" } }),
        ] {
            apply_config(&config, wrong);
            write(note()).await.unwrap();
        }
        assert_eq!(router.asked(), ["claude-haiku-5-5"; 3]);
        apply_config(&config, json!({ "small_models": [] }));
        let error = write(note()).await.unwrap_err();
        assert_eq!(error.code(), Some("router/no_model"));
    }
}
