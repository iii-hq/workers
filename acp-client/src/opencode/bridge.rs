//! A single ordered conversation. The subscription is live before the first
//! POST, even if OpenCode finishes the turn before replying to that POST.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader, DuplexStream};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::acp::{Out, Refusal};
use super::cards::Cards;
use super::children::Children;
use super::events::{self, Items};
use super::followups::Followups;
use super::server::{Server, id, lost};
use super::session::Session;
use crate::codex::items::chunk;

pub(super) async fn run(
    pipe: DuplexStream,
    ready: mpsc::Receiver<String>,
    pid: u32,
    password: String,
    asks: bool,
    variables: Value,
) {
    let (reader, writer) = tokio::io::split(pipe);
    let mut lines = BufReader::new(reader).lines();
    let mut out = Out(writer);
    let Ok(Some(line)) = lines.next_line().await else {
        return;
    };
    let Ok(hello) = serde_json::from_str::<Value>(&line) else {
        return;
    };
    if hello["method"] != "initialize" {
        return;
    }
    let (server, version, mut events) = match Server::open(ready, pid, password).await {
        Ok(open) => open,
        Err(error) => {
            out.reply(hello["id"].clone(), Err(error)).await;
            return;
        }
    };
    out.reply(
        hello["id"].clone(),
        Ok(json!({
            "protocolVersion":2,"info":{"name":"opencode","title":"OpenCode","version":version},
            "capabilities":{"session":{"prompt":{"image":{}}}},"authMethods":[]
        })),
    )
    .await;
    let mut chat = Chat::new(out, asks, variables);
    loop {
        let active = chat.active;
        let result = tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => chat.heard(&server, &line).await,
                _ => return,
            },
            event = events.next(&server) => match event {
                Ok(event) => chat.event(&server, &event).await,
                Err(error) => Err(error),
            },
            command = chat.session.commands.join_next(), if !chat.session.commands.is_empty() => {
                match command {
                    Some(Ok(Ok(true))) => {
                        chat.finish(events::end("end_turn")).await;
                        Ok(())
                    }
                    Some(Ok(Ok(false))) => Ok(()),
                    Some(Ok(Err(error))) => Err(error),
                    _ => Err(lost()),
                }
            },
            _ = tokio::time::sleep_until(chat.deadline.unwrap_or_else(Instant::now)),
                if chat.deadline.is_some() => Err(lost()),
        };
        if let Err(error) = result {
            if chat.active {
                chat.finish(events::failed(error)).await;
            }
            return;
        }
        if !active && chat.active {
            events.new_turn();
        }
    }
}

struct Chat {
    out: Out,
    session: Session,
    cards: Cards,
    items: HashMap<String, Items>,
    children: Children,
    active: bool,
    awaiting: Option<String>,
    deadline: Option<Instant>,
    followups: Followups,
    held_success: bool,
}

impl Chat {
    fn new(out: Out, asks: bool, variables: Value) -> Self {
        Self {
            out,
            session: Session::new(asks, variables),
            cards: Cards::default(),
            items: HashMap::new(),
            children: Children::default(),
            active: false,
            awaiting: None,
            deadline: None,
            followups: Followups::default(),
            held_success: false,
        }
    }

    fn progress(&mut self) {
        if let Some(deadline) = &mut self.deadline {
            *deadline = Instant::now() + Duration::from_secs(45);
        }
    }

    /// The sub-agents of a resumed session. The server is a new one, which
    /// has the environment of none.
    async fn restore(&self, server: &Server) -> Result<Children, Refusal> {
        let children = Children::restore(server, &self.session.key).await?;
        for key in children.keys() {
            self.session.give_environment(server, key).await?;
        }
        Ok(children)
    }

    async fn heard(&mut self, server: &Server, line: &str) -> Result<(), Refusal> {
        let frame: Value = serde_json::from_str(line).map_err(|_| lost())?;
        match (frame["method"].as_str(), frame.get("id")) {
            (Some(method), Some(number)) => {
                let mut result = self
                    .session
                    .request(server, method, &frame["params"], self.active)
                    .await;
                if method == "session/resume" && result.is_ok() {
                    match self.restore(server).await {
                        Ok(children) => self.children = children,
                        Err(error) => result = Err(error),
                    }
                }
                let begun = method == "session/prompt" && result.is_ok();
                if begun {
                    let message = result.as_ref().ok().and_then(|r| r["messageId"].as_str());
                    if !self.active {
                        self.awaiting = message.map(str::to_string);
                        self.deadline = message.map(|_| Instant::now() + Duration::from_secs(45));
                    } else if let Some(id) = message {
                        self.followups.sent(id)?;
                        self.out
                            .update(&self.session.key, chunk("user_message_chunk", id, ""))
                            .await;
                    }
                    self.active = true;
                }
                self.out.reply(number.clone(), result).await;
                if begun {
                    self.out
                        .update(
                            &self.session.key,
                            json!({"sessionUpdate":"state_update","state":"running"}),
                        )
                        .await;
                }
            }
            (Some("session/cancel"), None) => {
                let (stopped, withdrawn) = tokio::join!(
                    self.children.interrupt(server, &self.session.key),
                    self.followups.stop(
                        &mut self.out,
                        server,
                        &self.session.key,
                        self.awaiting.take()
                    ),
                );
                // No idle frame on an unconfirmed stop. EOF makes the
                // worker retire the process and reopen the session next time.
                if stopped.is_err() || withdrawn.is_err() {
                    self.active = false;
                }
                stopped?;
                withdrawn?;
                self.finish(events::end("cancelled")).await;
            }
            (None, Some(number)) => {
                if let Some(number) = number.as_u64() {
                    self.cards.answer(server, number, &frame["result"]).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn finish(&mut self, state: Value) {
        self.session.commands.shutdown().await;
        self.followups
            .finish(&mut self.out, &self.session.key)
            .await;
        self.active = false;
        self.held_success = false;
        self.deadline = None;
        self.awaiting = None;
        self.cards
            .withdraw(&mut self.out, &self.session.key, None)
            .await;
        self.items.remove(&self.session.key);
        self.out.update(&self.session.key, state).await;
    }

    async fn event(&mut self, server: &Server, event: &Value) -> Result<(), Refusal> {
        let name = event["type"].as_str().ok_or_else(lost)?;
        let data = &event["data"];
        let data = if name == "form.created" {
            &data["form"]
        } else {
            data
        };
        let Some(session) = data["sessionID"].as_str() else {
            return Ok(());
        };
        if self.session.key.is_empty() {
            return Ok(());
        }
        let own = session == self.session.key;
        if !own
            && !self
                .children
                .observe(&mut self.out, &self.session.key, session, name, data)
                .await?
        {
            if matches!(name, "permission.asked" | "form.created") {
                return super::cards::decline(
                    server,
                    &mut self.out,
                    &self.session.key,
                    data,
                    name == "form.created",
                )
                .await;
            }
            return Ok(());
        }
        // Before its model has answered, so before its first command.
        if !own && name == "session.created" {
            self.session.give_environment(server, session).await?;
        }
        self.progress();
        if own && matches!(name, "session.inbox.delivered" | "session.inbox.cancelled") {
            let settled = self
                .followups
                .settled(
                    &mut self.out,
                    session,
                    id(&data["inboxID"])?,
                    name == "session.inbox.delivered",
                )
                .await;
            if settled && self.held_success && !self.followups.pending() {
                self.held_success = false;
                self.deadline = None;
                if name == "session.inbox.cancelled" {
                    self.finish(events::end("end_turn")).await;
                    return Ok(());
                }
            }
        }
        match name {
            "session.execution.started" if own && self.held_success => {
                self.held_success = false;
                self.deadline = None;
            }
            "session.model.selected" | "session.agent.selected" if own => {
                if let Some(update) = self.session.picks.changed(name, data) {
                    self.out.update(session, update).await;
                }
                return Ok(());
            }
            "session.inbox.enqueued" if !own && data["item"]["type"] == "user" => {
                if let Some(parent) = self.children.parent(session) {
                    self.out.update(parent,json!({"sessionUpdate":"session_message","messageId":data["inboxID"],
                        "recipientSessionId":session,"content":[{"type":"text","text":data["item"]["payload"]["text"]}]})).await;
                }
            }
            "session.text.ended" if !own => {
                if let Some(parent) = self.children.parent(session) {
                    let items = self.items.entry(session.into()).or_default();
                    for update in items.updates(name, data, None) {
                        self.out.update(session, update).await;
                    }
                    self.out.update(parent,json!({"sessionUpdate":"session_message","messageId":data["assistantMessageID"],
                        "senderSessionId":session,"content":[{"type":"text","text":data["text"]}]})).await;
                    return Ok(());
                }
            }
            "permission.asked" | "form.created" => {
                if !self.active && own {
                    return super::cards::decline(
                        server,
                        &mut self.out,
                        &self.session.key,
                        data,
                        name == "form.created",
                    )
                    .await;
                }
                return self
                    .cards
                    .ask(&mut self.out, data, name == "form.created")
                    .await;
            }
            "permission.replied" | "form.replied" | "form.cancelled" => {
                let key = if name == "permission.replied" {
                    &data["requestID"]
                } else {
                    &data["id"]
                };
                self.cards
                    .withdraw(&mut self.out, session, Some(id(key)?))
                    .await;
                return Ok(());
            }
            // An earlier execution can end with the new message still in
            // the inbox. Its end doesn't settle a prompt not yet read.
            "session.inbox.delivered"
                if own
                    && self.awaiting.is_some()
                    && data["inboxID"].as_str() == self.awaiting.as_deref() =>
            {
                self.awaiting = None;
                self.deadline = None;
            }
            _ => {}
        }
        if let Some(state) = events::terminal(name, data) {
            if own {
                if !self.active {
                    self.items.remove(session);
                    if let Some(title) = state["error"]["message"].as_str() {
                        self.out.update(session, json!({"sessionUpdate":"notice","severity":"warning","title":title})).await;
                    }
                } else if name == "session.execution.succeeded" && self.followups.pending() {
                    self.held_success = true;
                    self.deadline = Some(Instant::now() + Duration::from_secs(45));
                } else if self.awaiting.is_none() {
                    self.finish(state).await;
                }
            } else {
                self.cards.withdraw(&mut self.out, session, None).await;
                self.items.remove(session);
                self.children.ended(&mut self.out, session, state).await;
            }
        } else {
            let items = self.items.entry(session.into()).or_default();
            let updates = items.updates(name, data, self.session.picks.window());
            items.check_size()?;
            for update in updates {
                self.out.update(session, update).await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message can join a command that runs for minutes before the next
    /// model call. Only silence should consume the delivery timeout.
    #[tokio::test(start_paused = true)]
    async fn progress_renews_the_delivery_deadline() {
        let (pipe, _peer) = tokio::io::duplex(256);
        let (_, writer) = tokio::io::split(pipe);
        let mut chat = Chat::new(Out(writer), true, json!({}));
        chat.deadline = Some(Instant::now() + Duration::from_secs(45));
        for _ in 0..4 {
            tokio::time::advance(Duration::from_secs(40)).await;
            assert!(chat.deadline.unwrap() > Instant::now());
            chat.progress();
        }
        tokio::time::advance(Duration::from_secs(46)).await;
        assert!(chat.deadline.unwrap() < Instant::now());
    }
}
