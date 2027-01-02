//! Requests sent by this worker for a chat.
use super::acp::{INTERNAL, INVALID, NO_METHOD, Refusal, refusal};
use super::cards;
use super::models::Picks;
use super::server::{Server, id, lost};
use serde_json::{Value, json};
use tokio::task::JoinSet;

const NO_ENVIRONMENT: &str =
    "OpenCode did not take the environment for the commands of this chat, so it was stopped.";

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
    /// Gives the commands of a session the ordinary agent environment. One
    /// without it, such as a sub-agent's, would get that of the server. It has
    /// no password any more, but what else we start it with: on any doubt the
    /// turn ends here.
    pub(super) async fn give_environment(
        &self,
        server: &Server,
        session: &str,
    ) -> Result<(), Refusal> {
        let path = format!("session/{session}/environment");
        let variables = json!({"variables": self.variables});
        server
            .call(reqwest::Method::PUT, &path, Some(variables))
            .await
            .map_err(|_| refusal(INTERNAL, NO_ENVIRONMENT))?;
        Ok(())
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
                    if self.asks && allows_more(session) {
                        return Err(refusal(
                            INVALID,
                            "This OpenCode session has its own permissions. Open a new session to use the chat's rules.",
                        ));
                    }
                    super::followups::clear_stranded(server, key).await?;
                    cards::clear_leftovers(server, key).await?;
                }
                self.give_environment(server, key).await?;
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

/// Whether a session's own rules allow more than single folders. OpenCode
/// stores those for each folder a chat over ACP named, such as that of the
/// attached files. What is done in them is asked about all the same.
fn allows_more(session: &Value) -> bool {
    let one_folder = |rule: &Value| {
        rule["action"] == "external_directory" && rule["resource"].as_str().is_some_and(is_folder)
    };
    let rules = session["permissions"].as_array().into_iter().flatten();
    rules
        .filter(|rule| rule["effect"] == "allow")
        .any(|rule| !one_folder(rule))
}

/// Everything in one folder: an absolute path with a name in it. A whole
/// disk, or a share on the network, is more than that.
fn is_folder(resource: &str) -> bool {
    let inside = resource.strip_suffix("/*");
    let Some(folder) = inside.or(resource.strip_suffix("\\*")) else {
        return false;
    };
    let path = match folder.as_bytes() {
        [disk, b':', ..] if disk.is_ascii_alphabetic() => &folder[2..],
        _ => folder,
    };
    let names: Vec<&str> = path.split(['/', '\\']).filter(|n| !n.is_empty()).collect();
    let share = match path.starts_with("//") || path.starts_with("\\\\") {
        true => 2,
        false => 0,
    };
    path.starts_with(['/', '\\'])
        && names.len() > share
        && !path.contains(['*', '?'])
        && !names.iter().any(|name| matches!(*name, "." | ".."))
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

    /// A chat that once ran over ACP has a rule for the folder of its
    /// attached files. It must open again; one that allows more must not.
    #[test]
    fn a_session_may_bring_single_folders_and_nothing_else() {
        let rule = |action: &str, resource: &str, effect: &str| json!({"action":action,"resource":resource,"effect":effect});
        let more = |rules: Value| allows_more(&json!({ "permissions": rules }));
        assert!(!allows_more(&json!({})));
        assert!(!more(json!([])));
        assert!(!more(json!([
            rule("external_directory", "/home/a/uploads/*", "allow"),
            rule("external_directory", "C:\\a\\uploads\\*", "allow"),
            rule("external_directory", "C:/a/*", "allow"),
            rule("external_directory", "//server/share/a/*", "allow"),
            rule("bash", "*", "deny"),
            rule("edit", "*", "ask"),
        ])));
        for (action, resource) in [
            ("external_directory", "*"),
            ("external_directory", "/*"),
            ("external_directory", "//*"),
            ("external_directory", "C:\\*"),
            ("external_directory", "C:/*"),
            ("external_directory", "\\\\*"),
            ("external_directory", "\\\\server\\share\\*"),
            ("external_directory", "/home/../*"),
            ("external_directory", "a/*"),
            ("external_directory", "/home/*/*"),
            ("external_directory", "/home/a"),
            ("*", "/home/a/*"),
            ("edit", "/home/a/*"),
            ("bash", "ls"),
        ] {
            let folder = rule("external_directory", "/home/a/uploads/*", "allow");
            let rules = json!([folder, rule(action, resource, "allow")]);
            assert!(more(rules), "{action} {resource}");
        }
        assert!(more(json!([{"effect":"allow"}])));
    }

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
