//! The model and agent of this session, with just this model's variants.
use serde_json::{Value, json};
use std::time::Duration;

use super::acp::{INTERNAL, INVALID, Refusal, refusal};
use super::server::Server;
use crate::codex::picks::{choice, select};

#[derive(Default)]
pub(super) struct Picks {
    models: Vec<Value>,
    agents: Vec<Value>,
    model: String,
    variant: String,
    mode: String,
}

fn slug(model: &Value) -> Option<String> {
    Some(format!(
        "{}/{}",
        model["providerID"].as_str()?,
        model["id"].as_str()?
    ))
}

fn unavailable() -> Refusal {
    refusal(
        INVALID,
        "OpenCode does not offer that choice in this folder.",
    )
}

async fn catalog(server: &Server) -> Result<Vec<Value>, Refusal> {
    // Plugins can register after the server starts. Wait for two matching
    // nonempty snapshots, within the worker's session-open deadline.
    let mut previous = Vec::new();
    for _ in 0..40 {
        match server.get("model").await {
            Ok(list) => {
                let rows = list["data"].as_array().ok_or_else(unavailable)?;
                let rows: Vec<_> = rows
                    .iter()
                    .filter(|m| m["enabled"] != false && slug(m).is_some())
                    .cloned()
                    .collect();
                if !rows.is_empty() && rows == previous {
                    return Ok(rows);
                }
                previous = rows;
            }
            Err(e) if e.code == INTERNAL => {}
            Err(e) => return Err(e),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if previous.is_empty() {
        return Err(refusal(
            INTERNAL,
            "OpenCode listed no models. Check its sign-in and try again.",
        ));
    }
    Ok(previous)
}

impl Picks {
    pub(super) async fn load(server: &Server, session: &Value) -> Result<Self, Refusal> {
        let models = catalog(server).await?;
        let agents = server.get("agent").await?;
        let agents = agents["data"]
            .as_array()
            .ok_or_else(unavailable)?
            .iter()
            .filter(|a| a["mode"] != "subagent" && a["hidden"] != true && a["id"].is_string())
            .cloned()
            .collect();
        let model = match session.get("model").filter(|m| slug(m).is_some()) {
            Some(model) => model.clone(),
            None => server.get("model/default").await?["data"].clone(),
        };
        Ok(Self {
            models,
            agents,
            model: slug(&model).unwrap_or_default(),
            variant: model["variant"].as_str().unwrap_or("default").into(),
            mode: session["agent"].as_str().unwrap_or_default().into(),
        })
    }

    fn current(&self) -> Option<&Value> {
        self.models
            .iter()
            .find(|m| slug(m).as_ref() == Some(&self.model))
    }

    pub(super) fn window(&self) -> Option<u64> {
        self.current()?["limit"]["context"].as_u64()
    }

    fn variants(&self) -> impl Iterator<Item = &str> {
        self.current()
            .and_then(|m| m["variants"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_str())
            .filter(|id| *id != "default")
    }

    pub(super) fn options(&self) -> Value {
        let mut options = Vec::new();
        let mut models = Vec::new();
        for model in &self.models {
            if let Some(id) = slug(model) {
                models.push(choice(&id, model["name"].as_str().unwrap_or(&id), &id));
            }
        }
        options.push(select(
            "model",
            "Model",
            "OpenCode model",
            "model",
            &self.model,
            models,
        ));
        let mut variants = vec![choice("default", "Default", "Use the model's default")];
        variants.extend(self.variants().map(|v| choice(v, v, "")));
        if variants.len() > 1 {
            options.push(select(
                "variant",
                "Variant",
                "Model variant",
                "thought_level",
                &self.variant,
                variants,
            ));
        }
        if !self.agents.is_empty() {
            let agents = self
                .agents
                .iter()
                .filter_map(|a| {
                    let id = a["id"].as_str()?;
                    Some(choice(
                        id,
                        a["name"].as_str().unwrap_or(id),
                        a["description"].as_str().unwrap_or_default(),
                    ))
                })
                .collect();
            options.push(select(
                "mode",
                "Agent",
                "OpenCode agent",
                "mode",
                &self.mode,
                agents,
            ));
        }
        json!(options)
    }

    /// An agent switch or a command may pick a new model itself.
    pub(super) fn changed(&mut self, event: &str, data: &Value) -> Option<Value> {
        if event == "session.agent.selected" {
            let agent = data["agent"].as_str()?;
            if agent == self.mode {
                return None;
            }
            self.mode = agent.into();
        } else {
            let model = slug(&data["model"])?;
            let variant = data["model"]["variant"].as_str().unwrap_or("default");
            if model == self.model && variant == self.variant {
                return None;
            }
            self.model = model;
            self.variant = variant.into();
        }
        Some(json!({"sessionUpdate":"config_option_update","configOptions":self.options()}))
    }

    pub(super) async fn set(
        &mut self,
        server: &Server,
        session: &str,
        params: &Value,
    ) -> Result<(), Refusal> {
        let value = params["value"].as_str().ok_or_else(unavailable)?;
        let (model, variant) = match params["configId"].as_str() {
            Some("mode") if self.agents.iter().any(|agent| agent["id"] == value) => {
                server
                    .post(&format!("session/{session}/agent"), json!({"agent":value}))
                    .await?;
                self.mode = value.into();
                return Ok(());
            }
            Some("model") => (value, "default"),
            Some("variant") if value == "default" || self.variants().any(|v| v == value) => {
                (self.model.as_str(), value)
            }
            _ => return Err(unavailable()),
        };
        let m = self
            .models
            .iter()
            .find(|m| slug(m).as_deref() == Some(model))
            .ok_or_else(unavailable)?;
        let mut selected = json!({"providerID":m["providerID"],"id":m["id"]});
        if variant != "default" {
            selected["variant"] = json!(variant);
        }
        server
            .post(
                &format!("session/{session}/model"),
                json!({"model":selected}),
            )
            .await?;
        self.model = model.into();
        self.variant = variant.into();
        Ok(())
    }
}
