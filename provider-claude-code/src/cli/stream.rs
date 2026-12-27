//! Streaming: the API's own events, through the proxy, into the Chat.
//!
//! The transcript only gets whole blocks; the stream proxy hands each event
//! of a main-thread (or sub-agent) request of a session this worker runs to a
//! sink here, which writes the reply into the Chat as it arrives, a batch
//! every [`STREAM_BATCH_MS`].

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::cli::chat::{call_block, stop_reason, tool_function_id};
use crate::cli::config::{NS, PROVIDER};
use crate::cli::proxy::{Headers, Sink, Tap};
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

pub const STREAM_BATCH_MS: u64 = 120;

enum SinkMsg {
    Event(Value),
    End(bool),
}

struct ChannelSink(mpsc::UnboundedSender<SinkMsg>);

impl Sink for ChannelSink {
    fn event(&mut self, event: Value) {
        let _ = self.0.send(SinkMsg::Event(event));
    }
    fn end(&mut self, aborted: bool) {
        let _ = self.0.send(SinkMsg::End(aborted));
    }
}

/// Which streams to read: a request of a session this worker runs, from its
/// main thread or one of its sub-agents.
pub fn tap(worker: Arc<Worker>) -> Tap {
    Arc::new(move |headers: &Headers| -> Option<Box<dyn Sink>> {
        let get = |key: &str| headers.get(key).map(String::as_str);
        let claude = get("x-claude-code-session-id");
        let agent = get("x-claude-code-agent-id");
        let auxiliary = get("x-claude-code-auxiliary-type");
        let class = get("x-claude-code-request-class");
        let session = claude.and_then(|c| worker.conversation_of_claude(c, None));
        if worker.config.debug {
            tracing::info!(
                session =
                    session
                        .as_deref()
                        .unwrap_or(if claude.is_some() { "unknown" } else { "none" }),
                agent = agent.is_some(),
                auxiliary = auxiliary.unwrap_or("no"),
                class = class.unwrap_or("-"),
                "api request"
            );
        }
        let session = session?;
        if auxiliary.is_some() {
            return None;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        match agent {
            // A sub-agent's requests come as class `subagent`, with the agent's id.
            Some(agent) => {
                if class.is_some_and(|c| c != "subagent" && c != "main") {
                    return None;
                }
                let (w, agent) = (worker.clone(), agent.to_string());
                tokio::spawn(async move {
                    if let Some(child) = w.child_for_stream(&session, &agent).await {
                        run_sink(w, child, rx).await;
                    }
                });
            }
            None => {
                if class.is_some_and(|c| c != "main") {
                    return None;
                }
                let w = worker.clone();
                tokio::spawn(run_sink(w, session, rx));
            }
        }
        Some(Box::new(ChannelSink(tx)))
    })
}

impl Worker {
    /// A sub-agent's first request can come before the worker has read its
    /// `.meta.json`: the events wait (in the channel) for the child, and are
    /// dropped if it never comes, as the transcript still brings the reply.
    async fn child_for_stream(self: &Arc<Self>, parent: &str, agent: &str) -> Option<String> {
        if let Some(child) = self.known_child(parent, agent) {
            return Some(child);
        }
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            self.with(parent, |s| s.last_child_scan = 0);
            self.scan_children(parent).await;
            if let Some(child) = self.known_child(parent, agent) {
                return Some(child);
            }
            sleep_ms(200).await;
        }
        None
    }

    /// Waits for the transcript reader to be idle, then reads what is left:
    /// tool results land before the next reply.
    pub(crate) async fn catch_up(self: &Arc<Self>, id: &str) {
        for _ in 0..40 {
            if self.with(id, |s| s.busy) != Some(true) {
                break;
            }
            sleep_ms(25).await;
        }
        self.poll_session(id).await;
    }

    /// The Chat's context meter: the tokens of the request Claude Code just sent.
    fn report_context(&self, id: &str, usage: &Value, model: Option<&str>) {
        let Some((turn, launch_model)) = self
            .with(id, |s| {
                if s.parent.is_some() {
                    return None;
                }
                Some((
                    s.turn_id()?,
                    s.launch.as_ref().and_then(|l| l.model.clone()),
                ))
            })
            .flatten()
        else {
            return;
        };
        let used = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .map(|k| usage[*k].as_u64().unwrap_or(0))
        .sum::<u64>();
        if used == 0 {
            return;
        }
        let model = model
            .and_then(crate::cli::catalog::model_id)
            .or(launch_model)
            .unwrap_or_else(|| "claude-opus-5-6".into());
        let size = crate::cli::catalog::context_window(&self.claude_config(id).config_dir, &model);
        self.call_void(
            "harness::turn::report",
            json!({ "session_id": id, "turn_id": turn, "kind": "progress", "context": { "used": used, "size": size } }),
        );
    }
}

/// Replies that broke off in the middle. When Claude Code asks for one again
/// by itself, the next try has an id of its own and says it all from the start.
/// Claude Code keeps only that one (seen on 2.1.358: a line `api_error` between
/// them, and nothing of the first), so the Chat does, too.
#[derive(Debug, Default)]
pub struct Cut {
    /// Those of the last request, with whether the Chat shows them.
    broken: Vec<(String, Arc<AtomicBool>)>,
    /// Claude Code said that it asks again.
    again: bool,
    /// Those that go as soon as the next try says something.
    replaced: Vec<(String, Arc<AtomicBool>)>,
}

impl Cut {
    fn off(&mut self, message: String, shown: Arc<AtomicBool>) {
        self.broken.push((message, shown));
    }

    /// Claude Code writes that a request failed and that it tries again.
    pub fn asked_again(&mut self) {
        self.again = true;
    }

    /// The next reply begins, and what Claude Code wrote before it was read.
    /// One it did not ask for again stays: cut off by a Stop or a message.
    pub fn next_reply(&mut self) {
        let broken = std::mem::take(&mut self.broken);
        if std::mem::take(&mut self.again) {
            self.replaced.extend(broken);
        }
    }
}

/// Whether the person reads something in it: a thought alone replaces nothing.
fn says_something(content: &[Value]) -> bool {
    let said = |block: &Value| match block["type"].as_str() {
        Some("text") => block["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
        Some("function_call") => true,
        _ => false,
    };
    content.iter().any(said)
}

impl Worker {
    /// Takes the tries out of the Chat that `content`, of the reply to the same
    /// request, replaces. Emptied, an entry shows nothing.
    pub(crate) async fn replace_cut(&self, id: &str, content: &[Value]) {
        if !says_something(content) {
            return;
        }
        let replaced = self.with(id, |s| std::mem::take(&mut s.cut.replaced));
        for (message, shown) in replaced.unwrap_or_default() {
            if !shown.load(Ordering::SeqCst) {
                continue;
            }
            tracing::info!(session = %id, "Claude Code asked again for a reply that broke off: the first try goes");
            let mut payload = json!({
                "session_id": id, "entry_id": format!("cc_{message}"), "content": [],
                "stop_reason": "end", "timestamp": now_ms(),
            });
            let origin = self.origin_of(id);
            if !origin.is_null() {
                payload["origin"] = origin;
            }
            self.write("session::update-message", payload).await;
        }
    }
}

enum Block {
    Text(String),
    Thinking(String),
    Call {
        id: String,
        name: String,
        input: Option<Value>,
    },
}

struct Stream {
    id: Option<String>,
    model: Option<String>,
    blocks: Vec<Option<Block>>,
    json: HashMap<usize, String>,
    stop: Option<String>,
    done: bool,
    aborted: bool,
    appended: Arc<AtomicBool>,
}

impl Stream {
    /// The blocks streamed so far; a call whose arguments are not whole yet
    /// shows their raw tail.
    fn content(&self, ctx: &crate::cli::labels::LabelCtx, last: bool) -> Vec<Value> {
        let mut out = Vec::new();
        for (index, b) in self.blocks.iter().enumerate() {
            match b {
                None => {}
                Some(Block::Call { id, name, input }) => {
                    let raw = self.json.get(&index).map(String::as_str).unwrap_or("");
                    if input.is_some() || last {
                        out.push(call_block(
                            id,
                            name,
                            input.as_ref().unwrap_or(&json!({})),
                            None,
                            ctx,
                        ));
                    } else {
                        out.push(call_block(
                            id,
                            name,
                            &Value::Object(crate::cli::labels::partial_fields(raw)),
                            Some(raw),
                            ctx,
                        ));
                    }
                }
                Some(Block::Text(t)) if !t.is_empty() => {
                    out.push(json!({ "type": "text", "text": t }))
                }
                Some(Block::Thinking(t)) if !t.is_empty() => {
                    out.push(json!({ "type": "thinking", "text": t }))
                }
                _ => {}
            }
        }
        out
    }
}

fn set_block(blocks: &mut Vec<Option<Block>>, index: usize, block: Block) {
    if blocks.len() <= index {
        blocks.resize_with(index + 1, || None);
    }
    blocks[index] = Some(block);
}

async fn run_sink(w: Arc<Worker>, id: String, mut rx: mpsc::UnboundedReceiver<SinkMsg>) {
    let mut st = Stream {
        id: None,
        model: None,
        blocks: Vec::new(),
        json: HashMap::new(),
        stop: None,
        done: false,
        aborted: false,
        appended: Arc::new(AtomicBool::new(false)),
    };
    let ctx = w.label_ctx(&id);
    let mut timer: Option<Instant> = None;
    loop {
        let msg = match timer {
            Some(at) => tokio::select! {
                msg = rx.recv() => msg,
                _ = tokio::time::sleep_until(at) => {
                    timer = None;
                    flush(&w, &id, &st, &ctx);
                    continue;
                }
            },
            None => rx.recv().await,
        };
        match msg {
            None => {
                // The proxy went away without an end.
                if !st.done {
                    st.done = true;
                    st.aborted = true;
                    flush(&w, &id, &st, &ctx);
                }
                return;
            }
            Some(SinkMsg::End(aborted)) => {
                if !st.done {
                    st.done = true;
                    st.aborted = aborted;
                    flush(&w, &id, &st, &ctx);
                }
                return;
            }
            Some(SinkMsg::Event(e)) => {
                let dirty = on_event(&w, &id, &mut st, &e);
                if st.done {
                    flush(&w, &id, &st, &ctx);
                    return;
                }
                if dirty && timer.is_none() {
                    timer = Some(Instant::now() + Duration::from_millis(STREAM_BATCH_MS));
                }
            }
        }
    }
}

/// Takes one API event in; answers whether the Chat's copy changed.
fn on_event(w: &Arc<Worker>, id: &str, st: &mut Stream, e: &Value) -> bool {
    let index = e["index"].as_u64().unwrap_or(0) as usize;
    match e["type"].as_str() {
        Some("message_start") => {
            st.id = e["message"]["id"].as_str().map(str::to_string);
            st.model = e["message"]["model"].as_str().map(str::to_string);
            let msg_id = st.id.clone();
            w.with(id, |s| {
                s.last_activity = now_ms();
                if let Some(m) = &msg_id {
                    s.streamed.insert(m.clone());
                }
            });
            let usage = e["message"]["usage"].clone();
            let model = st.model.clone();
            let (me, sid) = (w.clone(), id.to_string());
            if let Some(chain) = w.with(id, |s| s.chain.clone()) {
                chain.push(Box::pin(async move {
                    me.catch_up(&sid).await;
                    me.with(&sid, |s| s.cut.next_reply());
                    // Claude Code answers with no prompt from the Chat or the terminal: a turn of its own.
                    // A message from another session opens it itself.
                    me.wait_for_peer(&sid).await;
                    // During a "Switch now": what the stop caused opens no
                    // turn (`wake_on_output`).
                    if me.needs_wake(&sid) {
                        let reason = me.wake_reason(&sid);
                        me.wake_on_output(&sid, &reason).await;
                    }
                    if !usage.is_null() {
                        me.report_context(&sid, &usage, model.as_deref());
                    }
                }));
            }
            false
        }
        Some("content_block_start") => {
            let cb = &e["content_block"];
            match cb["type"].as_str() {
                Some("text") => set_block(
                    &mut st.blocks,
                    index,
                    Block::Text(cb["text"].as_str().unwrap_or("").into()),
                ),
                Some("thinking") => set_block(
                    &mut st.blocks,
                    index,
                    Block::Thinking(cb["thinking"].as_str().unwrap_or("").into()),
                ),
                Some("tool_use") | Some("server_tool_use") => {
                    if let (Some(call), Some(name)) = (cb["id"].as_str(), cb["name"].as_str()) {
                        let function = tool_function_id(name);
                        w.with(id, |s| s.calls.insert(call.to_string(), function));
                        let input = cb["input"]
                            .as_object()
                            .filter(|o| !o.is_empty())
                            .map(|o| Value::Object(o.clone()));
                        set_block(
                            &mut st.blocks,
                            index,
                            Block::Call {
                                id: call.into(),
                                name: name.into(),
                                input,
                            },
                        );
                    }
                }
                _ => {}
            }
            true
        }
        Some("content_block_delta") => {
            w.with(id, |s| s.last_activity = now_ms());
            let d = &e["delta"];
            let Some(Some(block)) = st.blocks.get_mut(index) else {
                return false;
            };
            match (d["type"].as_str(), block) {
                (Some("text_delta"), Block::Text(t)) => {
                    t.push_str(d["text"].as_str().unwrap_or(""))
                }
                (Some("thinking_delta"), Block::Thinking(t)) => {
                    t.push_str(d["thinking"].as_str().unwrap_or(""))
                }
                (Some("input_json_delta"), Block::Call { input, .. }) => {
                    let raw = st.json.entry(index).or_default();
                    raw.push_str(d["partial_json"].as_str().unwrap_or(""));
                    if let Ok(v) = serde_json::from_str::<Value>(raw) {
                        *input = Some(v);
                    }
                }
                _ => return false,
            }
            true
        }
        Some("message_delta") => {
            if let Some(stop) = e["delta"]["stop_reason"].as_str() {
                st.stop = Some(stop.to_string());
            }
            false
        }
        Some("message_stop") => {
            st.done = true;
            true
        }
        _ => false,
    }
}

/// Queues the Chat's copy of the reply so far behind the session's other writes.
fn flush(w: &Arc<Worker>, id: &str, st: &Stream, ctx: &crate::cli::labels::LabelCtx) {
    let Some(msg_id) = st.id.clone() else {
        return;
    };
    let last = st.done;
    let content = st.content(ctx, last);
    let stop = if last {
        if st.aborted && st.stop.is_none() {
            "aborted"
        } else {
            stop_reason(st.stop.as_deref())
        }
    } else {
        "end"
    };
    let model = st.model.clone().unwrap_or_else(|| "claude".into());
    let appended = st.appended.clone();
    if last && st.aborted && st.stop.is_none() {
        w.with(id, |s| s.cut.off(msg_id.clone(), appended.clone()));
    }
    let (me, sid) = (w.clone(), id.to_string());
    let Some(chain) = w.with(id, |s| s.chain.clone()) else {
        return;
    };
    chain.push(Box::pin(async move {
        if content.is_empty() && !appended.load(Ordering::SeqCst) {
            return;
        }
        me.replace_cut(&sid, &content).await;
        let entry_id = format!("cc_{msg_id}");
        let origin = me.origin_of(&sid);
        if !appended.swap(true, Ordering::SeqCst) {
            let mut message = json!({
                "role": "assistant", "content": content, "stop_reason": stop,
                "agent": NS, "provider": PROVIDER, "model": model, "timestamp": now_ms(),
            });
            if !last {
                message["streaming"] = Value::Bool(true);
            }
            let mut payload = json!({ "session_id": sid, "entry_id": entry_id, "message": message });
            if !origin.is_null() {
                payload["origin"] = origin;
            }
            me.write("session::append", payload).await;
        } else {
            let mut payload = json!({ "session_id": sid, "entry_id": entry_id, "content": content, "timestamp": now_ms() });
            if last {
                payload["stop_reason"] = Value::String(stop.into());
            } else {
                payload["streaming"] = Value::Bool(true);
            }
            if !origin.is_null() {
                payload["origin"] = origin;
            }
            me.write("session::update-message", payload).await;
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support;

    fn worker(dir: &std::path::Path) -> Arc<Worker> {
        let w = tests_support::worker(dir);
        tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), Sess::new("s1", "/tmp"));
        w
    }

    /// One reply as the API streams it, `whole` or broken off after `text`.
    async fn reply(w: &Arc<Worker>, message: &str, text: &str, whole: bool) {
        let (tx, rx) = mpsc::unbounded_channel();
        let block = |mut event: Value| {
            event["index"] = json!(0);
            SinkMsg::Event(event)
        };
        let _ = tx.send(SinkMsg::Event(
            json!({ "type": "message_start", "message": { "id": message, "model": "m" } }),
        ));
        let _ = tx.send(block(
            json!({ "type": "content_block_start", "content_block": { "type": "text", "text": "" } }),
        ));
        let _ = tx.send(block(
            json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } }),
        ));
        let _ = tx.send(match whole {
            true => SinkMsg::Event(json!({ "type": "message_stop" })),
            false => SinkMsg::End(true),
        });
        run_sink(w.clone(), "s1".into(), rx).await;
        // What was queued is written.
        let chain = w.with("s1", |s| s.chain.clone()).unwrap();
        chain.push(Box::pin(async {})).await.unwrap();
    }

    /// What the Chat shows of `message` in the end.
    fn shown(w: &Arc<Worker>, message: &str) -> Value {
        let entry = format!("cc_{message}");
        let last = tests_support::calls(w)
            .into_iter()
            .rfind(|(_, payload)| payload["entry_id"] == entry);
        let (function, mut payload) = last.expect("it was written");
        match function.as_str() {
            "session::append" => payload["message"]["content"].take(),
            _ => payload["content"].take(),
        }
    }

    async fn retries(w: &Arc<Worker>) {
        let line = json!({ "type": "system", "subtype": "api_error", "level": "error" });
        w.on_system("s1", &line).await;
    }

    // Prevents: the beginning of an answer twice in the Chat, once ending in the
    // middle of a sentence.
    #[tokio::test]
    async fn the_next_try_replaces_a_reply_that_broke_off() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "m1", "Rye needs", false).await;
        retries(&w).await;
        // A try that says nothing yet leaves the Chat as it is.
        reply(&w, "m2", " ", false).await;
        assert_eq!(shown(&w, "m1")[0]["text"], "Rye needs");
        retries(&w).await;
        reply(&w, "m3", "Rye needs a day.", true).await;
        for gone in ["m1", "m2"] {
            assert_eq!(shown(&w, gone), json!([]), "{gone}");
        }
        assert_eq!(shown(&w, "m3")[0]["text"], "Rye needs a day.");
    }

    // Prevents: half an answer lost after a Stop, or once Claude Code gave up.
    #[tokio::test]
    async fn a_reply_nobody_asks_for_again_stays() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "m1", "Rye needs", false).await;
        reply(&w, "m2", "Spelt, then.", true).await;
        // A later request that fails says nothing of the first.
        retries(&w).await;
        reply(&w, "m3", "Done.", true).await;
        assert_eq!(shown(&w, "m1")[0]["text"], "Rye needs");
        assert_eq!(shown(&w, "m2")[0]["text"], "Spelt, then.");

        w.with("s1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", 1))
        });
        reply(&w, "m4", "Barley", false).await;
        retries(&w).await;
        w.end_turn("s1", "failed", json!({}), false).await;
        reply(&w, "m5", "Hello.", true).await;
        assert_eq!(shown(&w, "m4")[0]["text"], "Barley");
    }
}
