//! What a schedule that starts an agent can run as, for the iii app's form:
//! the profiles that name a model (`directory::agents::list`) and the models
//! (`router::models::list`). A chat of the schedule's own needs one of them.

use std::time::Duration;

use iii_sdk::CallRequest;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::definition::{Definition, Work};
use crate::fire::FUNCTION_INFO_FN;
use crate::reader::{Reader, Told};

pub const AGENTS_FN: &str = "cron::schedules::agents";

pub const AGENTS_DESCRIPTION: &str = "What a saved schedule that starts an agent in a chat of its own can \
     run as: { profiles: [{ id, name, description?, model }], models: [{ id, name, provider? }], \
     harness, supports_only_if, last? }. supports_only_if means target.agent.only_if is available. \
     profiles are the agent profiles that name a model, models the router's \
     that take tools; target.agent takes a profile's id as profile or a model's id as model. \
     harness is false when there is no harness::send to start an agent with. last \
     ({ profile? } or { model? }) is what the latest such schedule saved runs as, if it is still \
     offered. For the iii app's form.";

const PROFILES_FN: &str = "directory::agents::list";
const MODELS_FN: &str = "router::models::list";
const SEND_FN: &str = "harness::send";
const TIMEOUT_MS: u64 = 3_000;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AgentsRequest {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentsResponse {
    pub profiles: Vec<ProfileChoice>,
    pub models: Vec<ModelChoice>,
    /// Whether an agent can be started at all: `harness::send` is there.
    pub harness: bool,
    /// Older workers reject an agent with an only_if field.
    #[serde(default)]
    pub supports_only_if: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<AsWhat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileChoice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The model its chats start on.
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelChoice {
    /// What `target.agent.model` takes.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// A profile, or a model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AsWhat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// What somebody saved last is theirs: an agent is not told.
impl Told for AgentsResponse {
    fn told_to(self, reader: &Reader) -> Self {
        match reader {
            Reader::Anybody => self,
            Reader::Agent(_) => Self { last: None, ..self },
        }
    }
}

fn text(row: &Value, key: &str) -> Option<String> {
    let text = row[key].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The profiles of a `directory::agents::list` answer a new chat can start
/// as: they name a model, and their chain resolves.
fn profiles(listing: &Value) -> Vec<ProfileChoice> {
    let rows = listing["agents"].as_array().into_iter().flatten();
    rows.filter(|row| row["hidden"] != json!(true) && row["inheritance_error"].is_null())
        .filter_map(|row| {
            let id = text(row, "id")?;
            Some(ProfileChoice {
                name: text(row, "name").unwrap_or_else(|| id.clone()),
                description: text(row, "description"),
                model: text(row, "model")?,
                id,
            })
        })
        .collect()
}

/// The model a new chat of the profile starts on. `None` when it names none, or
/// nobody can say.
pub async fn model_of_profile(bus: &dyn Bus, id: &str, patience: Duration) -> Option<String> {
    let call = Outgoing::new(PROFILES_FN, json!({}), patience);
    let listing = bus.call(call).await.ok()?;
    let mut profiles = profiles(&listing).into_iter();
    profiles.find(|it| it.id == id).map(|it| it.model)
}

/// The models of a `router::models::list` answer, each id once.
fn models(listing: &Value) -> Vec<ModelChoice> {
    let mut seen = std::collections::HashSet::new();
    let rows = listing["models"].as_array().into_iter().flatten();
    rows.filter_map(|row| {
        let id = text(row, "id")?;
        Some(ModelChoice {
            name: text(row, "display_name").unwrap_or_else(|| id.clone()),
            provider: text(row, "provider"),
            id,
        })
    })
    .filter(|model| seen.insert(model.id.clone()))
    .collect()
}

/// What the latest schedule saved that starts an agent in a chat of its own
/// runs as.
fn last_of(saved: &[impl AsRef<Definition>]) -> Option<AsWhat> {
    let latest = saved
        .iter()
        .map(AsRef::as_ref)
        .filter_map(|definition| match &definition.target {
            Work::Agent { agent }
                if agent.session_id.is_none() && agent.other_harness().is_none() =>
            {
                Some((definition.updated_at, agent))
            }
            _ => None,
        })
        .max_by_key(|(at, _)| *at)?;
    let agent = latest.1;
    Some(match &agent.profile {
        Some(profile) => AsWhat {
            profile: Some(profile.clone()),
            model: None,
        },
        None => AsWhat {
            profile: None,
            model: agent.model.clone(),
        },
    })
}

/// The answer, from what was asked, and `last` only if it is offered.
pub fn answer(
    profiles_listed: &Value,
    models_listed: &Value,
    harness: bool,
    saved: &[impl AsRef<Definition>],
) -> AgentsResponse {
    let (profiles, models) = (profiles(profiles_listed), models(models_listed));
    let last = last_of(saved).filter(|last| match (&last.profile, &last.model) {
        (Some(profile), _) => profiles.iter().any(|offered| offered.id == *profile),
        (None, Some(model)) => models.iter().any(|offered| offered.id == *model),
        (None, None) => false,
    });
    AgentsResponse {
        profiles,
        models,
        harness,
        supports_only_if: true,
        last,
    }
}

/// Asks the engine. One that is not there answers nothing.
pub async fn ask(iii: &iii_sdk::IIIClient, saved: &[impl AsRef<Definition>]) -> AgentsResponse {
    let call = |function_id: &'static str, payload: Value| async move {
        let request = CallRequest {
            timeout_ms: Some(TIMEOUT_MS),
            ..CallRequest::new(function_id, payload)
        };
        let answer: Result<Value, Error> = iii.call(request).await;
        answer.inspect_err(|error| tracing::debug!(function_id, %error, "not asked"))
    };
    let (profiles, models, send) = tokio::join!(
        call(PROFILES_FN, json!({})),
        call(MODELS_FN, json!({ "capability": "tools" })),
        call(FUNCTION_INFO_FN, json!({ "function_id": SEND_FN })),
    );
    let none = Value::Null;
    let harness = send.is_ok();
    answer(
        profiles.as_ref().unwrap_or(&none),
        models.as_ref().unwrap_or(&none),
        harness,
        saved,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::Utc;

    use super::*;
    use crate::definition::{AgentWork, EachRun, Wanted};

    fn agent(profile: Option<&str>, model: Option<&str>, at: i64) -> Definition {
        let wanted = Wanted {
            name: Some("Look at the queue".into()),
            expression: Some("0 0 9 * * *".into()),
            target: Some(Work::Agent {
                agent: AgentWork {
                    prompt: "Look at the queue".into(),
                    session_id: None,
                    profile: profile.map(str::to_string),
                    model: model.map(str::to_string),
                    harness: None,
                    each_run: EachRun::default(),
                    quiet: false,
                    only_if: None,
                },
            }),
            ..Wanted::default()
        };
        let mut made = Definition::new("s1".into(), wanted, "Acme".into(), Utc::now()).unwrap();
        made.updated_at = at;
        made
    }

    #[test]
    fn a_profile_is_offered_when_it_names_a_model() {
        let profiles = json!({ "agents": [
            { "id": "default", "name": "Default", "description": "", "model": null },
            { "id": "ops", "name": "Ops", "description": "Keeps things up", "model": "m-2" },
            { "id": "old", "name": "Old", "model": "m-2", "inheritance_error": "no parent" },
            { "id": "quiet", "name": "Quiet", "model": "m-2", "hidden": true },
        ] });
        let models = json!({ "models": [
            { "id": "m-1", "provider": "acme-ai", "display_name": "Acme One" },
            { "id": "m-2", "provider": "acme-ai" },
            { "id": "m-2", "provider": "other" },
            { "provider": "nobody" },
        ] });
        let saved = [agent(None, Some("m-1"), 5), agent(Some("ops"), None, 9)].map(Arc::new);
        let told = answer(&profiles, &models, true, &saved);
        assert_eq!(
            json!(told),
            json!({
                "profiles": [
                    { "id": "ops", "name": "Ops", "description": "Keeps things up", "model": "m-2" },
                ],
                "models": [
                    { "id": "m-1", "name": "Acme One", "provider": "acme-ai" },
                    { "id": "m-2", "name": "m-2", "provider": "acme-ai" },
                ],
                "harness": true,
                "supports_only_if": true,
                "last": { "profile": "ops" },
            })
        );
        // What is not offered any more is not the last.
        let gone = answer(&json!({}), &models, true, &saved);
        assert_eq!(gone.last, None);
        let older = answer(&json!({}), &models, true, &saved[..1]);
        assert_eq!(
            older.last,
            Some(AsWhat {
                profile: None,
                model: Some("m-1".into())
            })
        );
        // Without the harness nothing starts an agent.
        let alone = answer(&Value::Null, &Value::Null, false, &[] as &[Arc<Definition>]);
        assert_eq!(
            json!(alone),
            json!({ "profiles": [], "models": [], "harness": false, "supports_only_if": true })
        );
        assert_eq!(gone.told_to(&Reader::Agent(Some("s".into()))).last, None);
    }
}
