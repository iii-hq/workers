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
use crate::cli::util::{BoundedSet, now_ms, sleep_ms};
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
    /// tool results land before the next reply. A look for who got a message,
    /// which has an end of its own, is waited for, and its result after it.
    pub(crate) async fn catch_up(self: &Arc<Self>, id: &str) {
        let mut left = 40;
        loop {
            let reads = self.with(id, |s| {
                let looks = s.looks_until.is_some_and(|until| until > Instant::now());
                s.busy.then_some(looks)
            });
            let Some(looks) = reads.flatten() else {
                break;
            };
            if looks {
                left = 40;
            } else if left == 0 {
                break;
            } else {
                left -= 1;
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
        let size = self.compact_window(id, &model);
        self.call_void(
            "harness::turn::report",
            json!({ "session_id": id, "turn_id": turn, "kind": "progress", "context": { "used": used, "size": size } }),
        );
    }
}

/// A reply whose stream ended in the middle, as the Chat has it.
#[derive(Debug)]
struct Broken {
    message: String,
    /// Whether the Chat shows it.
    shown: Arc<AtomicBool>,
    /// Its finished blocks.
    whole: Vec<Value>,
}

/// Replies that broke off in the middle, for the next one of the same work.
///
/// Claude Code asks again by itself, under a new message id. It keeps the
/// blocks that were finished, with a line each in its transcript, and goes on
/// after them; of an unfinished one it keeps nothing and says it again (tried
/// with 2.1.358). So the Chat keeps the same. How it says that it asks again
/// differs with what broke, and sometimes it does not, so what counts is that
/// a reply follows with no Stop and no message in between.
pub struct Cut {
    broken: Vec<Broken>,
    /// Those that go as soon as the reply after them says something.
    replaced: Vec<Broken>,
    /// The replies with a line in the transcript, the newest ones.
    written: BoundedSet<String>,
}

impl Default for Cut {
    fn default() -> Self {
        Self {
            broken: Vec::new(),
            replaced: Vec::new(),
            written: BoundedSet::new(50),
        }
    }
}

impl Cut {
    /// The transcript has a line of the reply `message`.
    pub fn in_transcript(&mut self, message: &str) {
        self.written.insert(message.to_string());
    }

    /// The reply `message` begins, and what Claude Code wrote before it was read.
    pub fn next_reply(&mut self, message: &str) {
        let (own, before): (Vec<_>, Vec<_>) = std::mem::take(&mut self.broken)
            .into_iter()
            .partition(|cut| cut.message == message);
        self.broken = own;
        for mut cut in before {
            if !self.written.contains(&cut.message) {
                cut.whole.clear();
            }
            self.replaced.push(cut);
        }
    }

    /// A Stop, a message, the end of the work: what broke off stays.
    pub fn stays(&mut self) {
        self.broken.clear();
        self.replaced.clear();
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
    /// `content` is what the reply `message` says so far: the replies before
    /// it that broke off keep only their finished blocks. An entry left with
    /// none shows nothing.
    pub(crate) async fn replace_cut(&self, id: &str, message: &str, content: &[Value]) {
        if !says_something(content) {
            return;
        }
        let replaced = self.with(id, |s| {
            let (own, before): (Vec<_>, Vec<_>) = std::mem::take(&mut s.cut.replaced)
                .into_iter()
                .partition(|cut| cut.message == message);
            s.cut.replaced = own;
            before
        });
        for cut in replaced.unwrap_or_default() {
            if !cut.shown.load(Ordering::SeqCst) {
                continue;
            }
            tracing::info!(session = %id, kept = cut.whole.len(), "Claude Code asked again for a reply that broke off: its unfinished end goes");
            let mut payload = json!({
                "session_id": id, "entry_id": format!("cc_{}", cut.message), "content": cut.whole,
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
    /// The blocks that came whole.
    whole: Vec<usize>,
    stop: Option<String>,
    done: bool,
    aborted: bool,
    appended: Arc<AtomicBool>,
}

impl Stream {
    /// The blocks streamed so far; a call whose arguments are not whole yet
    /// shows their raw tail.
    fn content(&self, ctx: &crate::cli::labels::LabelCtx, last: bool) -> Vec<Value> {
        self.content_of(ctx, last, |_| true)
    }

    fn content_of(
        &self,
        ctx: &crate::cli::labels::LabelCtx,
        last: bool,
        which: impl Fn(usize) -> bool,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        for (index, b) in self.blocks.iter().enumerate().filter(|(i, _)| which(*i)) {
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
        whole: Vec::new(),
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
            let message = st.id.clone().unwrap_or_default();
            let (me, sid) = (w.clone(), id.to_string());
            if let Some(chain) = w.with(id, |s| s.chain.clone()) {
                chain.push(Box::pin(async move {
                    me.catch_up(&sid).await;
                    me.with(&sid, |s| s.cut.next_reply(&message));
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
        Some("content_block_stop") => {
            st.whole.push(index);
            false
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
    if last && st.stop.is_none() {
        let cut = Broken {
            message: msg_id.clone(),
            shown: appended.clone(),
            whole: st.content_of(ctx, true, |index| st.whole.contains(&index)),
        };
        w.with(id, |s| s.cut.broken.push(cut));
    }
    let (me, sid) = (w.clone(), id.to_string());
    let Some(chain) = w.with(id, |s| s.chain.clone()) else {
        return;
    };
    chain.push(Box::pin(async move {
        if content.is_empty() && !appended.load(Ordering::SeqCst) {
            return;
        }
        me.replace_cut(&sid, &msg_id, &content).await;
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
        turn(&w);
        w
    }

    /// A turn runs.
    fn turn(w: &Worker) {
        w.with("s1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", 1))
        });
    }

    /// How a made-up reply ends.
    #[derive(Clone, Copy, PartialEq)]
    enum Ends {
        Whole,
        /// The connection drops.
        Dropped,
        /// The API sends an error and closes.
        Error,
    }

    /// One reply as the API streams it: a block for each of `texts`, the last
    /// one unfinished unless the reply comes whole.
    async fn reply(w: &Arc<Worker>, message: &str, texts: &[&str], ends: Ends) {
        let (tx, rx) = mpsc::unbounded_channel();
        let send = |event: Value| tx.send(SinkMsg::Event(event)).unwrap();
        send(json!({ "type": "message_start", "message": { "id": message, "model": "m" } }));
        for (index, text) in texts.iter().enumerate() {
            send(
                json!({ "type": "content_block_start", "index": index, "content_block": { "type": "text", "text": "" } }),
            );
            send(
                json!({ "type": "content_block_delta", "index": index, "delta": { "type": "text_delta", "text": text } }),
            );
            if ends == Ends::Whole || index + 1 < texts.len() {
                send(json!({ "type": "content_block_stop", "index": index }));
            }
        }
        if ends == Ends::Whole {
            send(json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" } }));
            send(json!({ "type": "message_stop" }));
        }
        tx.send(SinkMsg::End(ends == Ends::Dropped)).unwrap();
        run_sink(w.clone(), "s1".into(), rx).await;
        // What was queued is written.
        let chain = w.with("s1", |s| s.chain.clone()).unwrap();
        chain.push(Box::pin(async {})).await.unwrap();
    }

    /// The transcript's line of a block of `message`.
    async fn line(w: &Arc<Worker>, message: &str, text: &str) {
        let line = json!({ "type": "assistant", "message": {
            "id": message, "role": "assistant", "model": "m",
            "content": [{ "type": "text", "text": text }],
        } });
        w.on_assistant("s1", &line).await;
    }

    /// The texts the Chat shows of `message` in the end.
    fn shown(w: &Arc<Worker>, message: &str) -> Vec<String> {
        let entry = format!("cc_{message}");
        let (function, payload) = tests_support::calls(w)
            .into_iter()
            .rfind(|(_, payload)| payload["entry_id"] == entry)
            .expect("it was written");
        let content = match function.as_str() {
            "session::append" => &payload["message"]["content"],
            _ => &payload["content"],
        };
        let texts = content.as_array().unwrap().iter();
        texts
            .map(|block| block["text"].as_str().unwrap().to_string())
            .collect()
    }

    // Prevents: the beginning of an answer twice in the Chat, once ending in the
    // middle of a sentence.
    #[tokio::test]
    async fn the_next_try_replaces_a_reply_that_broke_off() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "m1", &["Rye needs"], Ends::Dropped).await;
        // A try that says nothing yet leaves the Chat as it is.
        reply(&w, "m2", &[" "], Ends::Error).await;
        assert_eq!(shown(&w, "m1"), ["Rye needs"]);
        reply(&w, "m3", &["Rye needs a day."], Ends::Whole).await;
        assert!(shown(&w, "m1").is_empty());
        assert!(shown(&w, "m2").is_empty());
        assert_eq!(shown(&w, "m3"), ["Rye needs a day."]);

        // The next try can come whole, without a stream.
        reply(&w, "m4", &["Bake"], Ends::Error).await;
        line(&w, "m5", "Bake it dark.").await;
        assert!(shown(&w, "m4").is_empty());
        assert_eq!(shown(&w, "m5"), ["Bake it dark."]);
    }

    // Prevents: the part of an answer lost that Claude Code kept and goes on from.
    #[tokio::test]
    async fn the_finished_blocks_of_a_reply_that_broke_off_stay() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "m1", &["Rye needs a day.", "Spelt ne"], Ends::Dropped).await;
        line(&w, "m1", "Rye needs a day.").await;
        reply(&w, "m2", &["Spelt needs less."], Ends::Whole).await;
        assert_eq!(shown(&w, "m1"), ["Rye needs a day."]);
        assert_eq!(shown(&w, "m2"), ["Spelt needs less."]);

        // The next try comes whole, without a stream.
        reply(&w, "m5", &["Oats.", "Bar"], Ends::Dropped).await;
        line(&w, "m5", "Oats.").await;
        line(&w, "m6", "Barley.").await;
        assert_eq!(shown(&w, "m5"), ["Oats."]);
        assert_eq!(shown(&w, "m6"), ["Barley."]);

        // Claude Code kept none of them, so the next try says it all.
        reply(&w, "m3", &["One.", "Tw"], Ends::Dropped).await;
        reply(&w, "m4", &["One. Two."], Ends::Whole).await;
        assert!(shown(&w, "m3").is_empty());
    }

    // Prevents: half an answer lost after a Stop, a message, or Claude Code's last try.
    #[tokio::test]
    async fn a_reply_nobody_asks_for_again_stays() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "m1", &["Rye needs"], Ends::Dropped).await;
        w.end_turn("s1", "failed", json!({}), false).await;
        turn(&w);
        reply(&w, "m2", &["Hello."], Ends::Whole).await;
        assert_eq!(shown(&w, "m1"), ["Rye needs"]);

        reply(&w, "m3", &["Barley"], Ends::Dropped).await;
        let typed = json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": "And oats?" } });
        w.on_user("s1", &typed).await;
        turn(&w);
        reply(&w, "m4", &["Oats too."], Ends::Whole).await;
        assert_eq!(shown(&w, "m3"), ["Barley"]);
    }
}
