//! Requests sent by this worker for a chat.
use super::acp::{INVALID, NO_METHOD, Refusal, refusal};
use super::cards;
use super::models::Picks;
use super::server::{Server, id, lost};
use serde_json::{Value, json};
use tokio::task::JoinSet;

#[derive(Default)]
pub(super) struct Session {
    pub(super) key: String,
    pub(super) picks: Picks,
    pub(super) commands: JoinSet<Result<bool, Refusal>>,
    available: Vec<Value>,
    variables: Value,
    asks: bool,
}

impl Session {
    pub(super) fn new(asks: bool, variables: Value) -> Self {
        Self {
            asks,
            variables,
            ..Self::default()
        }
    }
    pub(super) async fn request(
        &mut self,
        server: &Server,
        method: &str,
        params: &Value,
        active: bool,
    ) -> Result<Value, Refusal> {
        match method {
            "session/new" | "session/resume" => {
                let resume = method == "session/resume";
                let result = if resume {
                    let session = id(&params["sessionId"])?;
                    server.get(&format!("session/{session}")).await?
                } else {
                    server.post("session", json!({})).await?
                };
                let session = &result["data"];
                let key = id(&session["id"])?;
                if resume {
                    if params["sessionId"] != key {
                        return Err(lost());
                    }
                    // Session rules take precedence over the agent's. Never
                    // override a person's own rules with a blanket allow.
                    if self.asks
                        && session["permissions"]
                            .as_array()
                            .is_some_and(|rules| rules.iter().any(|r| r["effect"] == "allow"))
                    {
                        return Err(refusal(
                            INVALID,
                            "This OpenCode session has its own permissions. Open a new session to use the chat's rules.",
                        ));
                    }
                    super::followups::clear_stranded(server, key).await?;
                    cards::clear_leftovers(server, key).await?;
                }
                // Give local tools the ordinary agent environment.
                server
                    .call(
                        reqwest::Method::PUT,
                        &format!("session/{key}/environment"),
                        Some(json!({"variables":self.variables})),
                    )
                    .await?;
                self.picks = Picks::load(server, session).await?;
                self.key = key.into();
                let list = server.get("command").await?;
                self.available = list["data"].as_array().cloned().ok_or_else(lost)?;
                if !self.available.iter().any(|c| c["name"] == "compact") {
                    self.available
                        .push(json!({"name":"compact","description":"Compact the conversation"}));
                }
                Ok(
                    json!({"sessionId":key,"configOptions":self.picks.options(),"availableCommands":self.available}),
                )
            }
            _ if self.key.is_empty() || params["sessionId"] != self.key => {
                Err(refusal(INVALID, "OpenCode has no such session open."))
            }
            "session/set_config_option" => {
                self.picks.set(server, &self.key, params).await?;
                Ok(json!({"configOptions":self.picks.options()}))
            }
            "session/prompt" => {
                let mut body = prompt(&params["prompt"])?;
                if active {
                    body["metadata"] = json!({"iiiFollowup":true});
                }
                let words = body["text"].as_str().unwrap_or_default();
                let slash = words
                    .strip_prefix('/')
                    .filter(|_| body["files"] == json!([]));
                let response = if slash == Some("compact") {
                    server
                        .post(&format!("session/{}/compact", self.key), json!({}))
                        .await?
                } else if let Some((name, args)) =
                    slash.map(|s| s.split_once(char::is_whitespace).unwrap_or((s, "")))
                    && self.available.iter().any(|c| c["name"] == name)
                {
                    let server = server.clone();
                    let session = self.key.clone();
                    let command = json!({"name":name,"text":args});
                    self.commands.spawn(async move {
                        server
                            .command(&format!("session/{session}/command"), command)
                            .await?;
                        // Local commands need no model and produce no end.
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        let active = server.get("session/active").await?;
                        Ok(!active["data"]
                            .as_object()
                            .ok_or_else(lost)?
                            .contains_key(&session))
                    });
                    return Ok(json!({}));
                } else {
                    server
                        .post(&format!("session/{}/prompt", self.key), body)
                        .await?
                };
                let key = id(&response["data"]["id"])?;
                if response["data"]["sessionID"] != self.key {
                    return Err(lost());
                }
                Ok(json!({"messageId":key}))
            }
            "session/close" => Ok(json!({})),
            _ => Err(refusal(
                NO_METHOD,
                "OpenCode does not support that request.",
            )),
        }
    }
}

fn prompt(blocks: &Value) -> Result<Value, Refusal> {
    let mut files = Vec::new();
    let mut text = Vec::new();
    for block in blocks.as_array().ok_or_else(lost)? {
        match block["type"].as_str() {
            Some("text") => text.push(block["text"].as_str().ok_or_else(lost)?),
            Some("image") => {
                let mime = block["mimeType"].as_str().ok_or_else(lost)?;
                let data = block["data"].as_str().ok_or_else(lost)?;
                files.push(json!({"uri":format!("data:{mime};base64,{data}")}));
            }
            _ => return Err(refusal(INVALID, "OpenCode takes only text and pictures.")),
        }
    }
    Ok(json!({"text":text.join("\n\n"),"files":files,"delivery":"steer"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prevents an attached picture being lost when the prompt includes
    /// both the worker's note and the person's own words.
    #[test]
    fn text_and_pictures_travel_together() {
        let parts = json!([{"type":"text","text":"note"},{"type":"image","mimeType":"image/png","data":"YWJj"},
            {"type":"text","text":"look"}]);
        let body = prompt(&parts).unwrap();
        assert_eq!(body["text"], "note\n\nlook");
        assert_eq!(body["files"], json!([{"uri":"data:image/png;base64,YWJj"}]));
    }
}
