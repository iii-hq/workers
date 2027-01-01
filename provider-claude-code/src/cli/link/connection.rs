//! Requests both ways over a pair of streams, and everything else in the
//! order it came.

use super::message::{self, Incoming};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

/// What Claude Code may ask that reaches the conversation. It waits for an
/// answer to everything it asks, so the rest is refused at once.
const SHOWN: &[&str] = &["can_use_tool"];
/// How long a Claude Code that reads no more is still listened to.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// What Claude Code said, in its order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Message(Value),
    /// It waits for [`Link::answer`] under this id. No answer is never a yes.
    Asked {
        id: String,
        request: Value,
    },
    /// It no longer waits for this one.
    Withdrawn {
        id: String,
    },
    /// Nothing more comes. Always the last one.
    Ended,
}

/// Why a request of this worker's got no yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// Claude Code said no, with its words.
    Refused(String),
    /// It said nothing in time; it may still have done it.
    Silent,
    /// The connection is gone.
    Gone,
}

impl Failed {
    /// For the log: Claude Code's words may name private things.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Refused(_) => "refused",
            Self::Silent => "silent",
            Self::Gone => "gone",
        }
    }
}

type Waiting = HashMap<String, oneshot::Sender<Result<Value, String>>>;

/// The requests under way; `None` once nothing can answer them any more.
#[derive(Debug, Clone)]
struct Requests(Arc<Mutex<Option<Waiting>>>);

impl Requests {
    fn lock(&self) -> MutexGuard<'_, Option<Waiting>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, id: &str) -> Option<oneshot::Sender<Result<Value, String>>> {
        self.lock().as_mut()?.remove(id)
    }
}

/// The writing half. Its clones are the same connection.
#[derive(Debug, Clone)]
pub struct Link {
    lines: mpsc::UnboundedSender<Option<Value>>,
    requests: Requests,
}

/// Speaks over `reader` and `writer` until one of them ends.
pub fn connect(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
) -> (Link, mpsc::UnboundedReceiver<Event>) {
    let (lines, queued) = mpsc::unbounded_channel();
    // Unbounded on purpose: a full channel would stop the reading, and with
    // it the answers the one who should empty it may be waiting for.
    let (events, received) = mpsc::unbounded_channel();
    let link = Link {
        lines,
        requests: Requests(Arc::new(Mutex::new(Some(HashMap::new())))),
    };
    let (failed, failure) = oneshot::channel();
    tokio::spawn(write_lines(writer, queued, failed));
    let reading = link.clone();
    tokio::spawn(async move {
        // Closing the input on purpose still lets Claude Code finish its reply.
        // A broken pipe ends both halves. Only this task sends events.
        let read = read_lines(reader, &reading, &events);
        tokio::pin!(read);
        tokio::select! {
            biased;
            () = &mut read => {}
            // It may have said why it ended just before.
            Ok(()) = failure => drop(tokio::time::timeout(LAST_WORDS, read).await),
        }
        // Dropping the senders answers every request under way with Gone.
        reading.requests.lock().take();
        reading.close();
        let _ = events.send(Event::Ended);
    });
    (link, received)
}

impl Link {
    pub(super) fn ended(&self) -> bool {
        self.requests.lock().is_none()
    }

    /// Queues the request now. Only the answer waits.
    pub fn ask(
        &self,
        subtype: &str,
        fields: Map<String, Value>,
        limit: Duration,
    ) -> impl Future<Output = Result<Value, Failed>> + use<> {
        let id = uuid::Uuid::new_v4().to_string();
        let (sender, answer) = oneshot::channel();
        let requests = self.requests.clone();
        let queued = {
            let mut guard = requests.lock();
            guard.as_mut().ok_or(Failed::Gone).and_then(|waiting| {
                waiting.insert(id.clone(), sender);
                self.write(message::request(&id, subtype, fields))
                    .inspect_err(|_| {
                        waiting.remove(&id);
                    })
            })
        };
        async move {
            queued?;
            match tokio::time::timeout(limit, answer).await {
                Ok(Ok(answer)) => answer.map_err(Failed::Refused),
                Ok(Err(_)) => Err(Failed::Gone),
                Err(_) => {
                    requests.take(&id);
                    Err(Failed::Silent)
                }
            }
        }
    }

    /// Hands over a line. That Claude Code has it, only Claude Code can say:
    /// it reports `queued` for a message, and names it in its replies.
    pub fn write(&self, line: Value) -> Result<(), Failed> {
        self.lines.send(Some(line)).map_err(|_| Failed::Gone)
    }

    /// The answer to an [`Event::Asked`].
    pub fn answer(&self, id: &str, answer: Result<Value, String>) -> Result<(), Failed> {
        self.write(message::answer(id, answer))
    }

    /// Closes Claude Code's input, after what was handed over before.
    pub fn close(&self) {
        let _ = self.lines.send(None);
    }
}

async fn write_lines(
    mut writer: impl AsyncWrite + Unpin,
    mut queued: mpsc::UnboundedReceiver<Option<Value>>,
    failed: oneshot::Sender<()>,
) {
    while let Some(Some(line)) = queued.recv().await {
        let line = format!("{line}\n");
        let written = async {
            writer.write_all(line.as_bytes()).await?;
            writer.flush().await
        };
        if let Err(error) = written.await {
            tracing::debug!(%error, "Claude Code no longer reads");
            queued.close();
            let _ = failed.send(());
            return;
        }
    }
    let _ = writer.shutdown().await;
}

async fn read_lines(
    reader: impl AsyncRead + Unpin,
    link: &Link,
    events: &mpsc::UnboundedSender<Event>,
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(%error, "reading Claude Code failed");
                break;
            }
        }
        let event = match message::read(&String::from_utf8_lossy(&line)) {
            Incoming::Message(message) => Event::Message(message),
            Incoming::Withdrawn { id } => Event::Withdrawn { id },
            Incoming::Answer { id, answer } => {
                if let Some(waiting) = link.requests.take(&id) {
                    let _ = waiting.send(answer);
                }
                continue;
            }
            Incoming::Asked { id, request } => {
                let subtype = request["subtype"].as_str().unwrap_or_default();
                if !SHOWN.contains(&subtype) {
                    tracing::info!(
                        subtype,
                        "Claude Code asks what iii has no place for; refused"
                    );
                    let _ = link.answer(&id, Err(format!("iii does not support {subtype:?}")));
                    continue;
                }
                Event::Asked { id, request }
            }
            Incoming::Nothing => continue,
        };
        // Nobody listens any more: go on reading, or Claude Code stands
        // still with a full pipe and never sees its input close.
        let _ = events.send(event);
    }
}

/// The handshake. Its answer names the models, the commands and the account,
/// without a request to the model.
pub async fn initialize(link: &Link, limit: Duration) -> Result<Value, Failed> {
    let fields = Map::from_iter([("hooks".to_string(), Value::Null)]);
    link.ask("initialize", fields, limit).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{DuplexStream, Lines, ReadHalf, WriteHalf};

    const SOON: Duration = Duration::from_secs(5);

    /// Claude Code's end of the connection, played by the test.
    struct Claude {
        hears: Lines<BufReader<ReadHalf<DuplexStream>>>,
        says: WriteHalf<DuplexStream>,
    }

    impl Claude {
        async fn hear(&mut self) -> Value {
            let line = tokio::time::timeout(SOON, self.hears.next_line()).await;
            serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
        }

        async fn say(&mut self, line: Value) {
            let line = format!("{line}\n");
            self.says.write_all(line.as_bytes()).await.unwrap();
        }
    }

    fn pair() -> (Link, mpsc::UnboundedReceiver<Event>, Claude) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (reader, writer) = tokio::io::split(ours);
        let (hears, says) = tokio::io::split(theirs);
        let (link, events) = connect(reader, writer);
        let hears = BufReader::new(hears).lines();
        (link, events, Claude { hears, says })
    }

    async fn next(events: &mut mpsc::UnboundedReceiver<Event>) -> Event {
        let event = tokio::time::timeout(SOON, events.recv()).await;
        event.unwrap().unwrap()
    }

    fn yes(id: &Value, response: Value) -> Value {
        json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": id, "response": response },
        })
    }

    // Prevents: two requests at once getting each other's answer.
    #[tokio::test]
    async fn each_request_gets_its_own_answer_in_any_order() {
        let (link, _events, mut claude) = pair();
        let ask = |name: &'static str| {
            let link = link.clone();
            tokio::spawn(async move { link.ask(name, Map::new(), SOON).await })
        };
        let first = ask("interrupt");
        let one = claude.hear().await;
        let second = ask("get_context_usage");
        let two = claude.hear().await;
        claude.say(yes(&two["request_id"], json!(2))).await;
        claude.say(yes(&one["request_id"], json!(1))).await;
        assert_eq!(first.await.unwrap(), Ok(json!(1)));
        assert_eq!(second.await.unwrap(), Ok(json!(2)));
        assert_eq!(one["request"], json!({ "subtype": "interrupt" }));
    }

    #[tokio::test]
    async fn a_refusal_keeps_claude_codes_words() {
        let (link, _events, mut claude) = pair();
        let asked = tokio::spawn(async move { initialize(&link, SOON).await });
        let id = claude.hear().await["request_id"].clone();
        let no = json!({ "subtype": "error", "request_id": id, "error": "not in this version" });
        claude
            .say(json!({ "type": "control_response", "response": no }))
            .await;
        assert_eq!(
            asked.await.unwrap(),
            Err(Failed::Refused("not in this version".into()))
        );
    }

    // Prevents: a turn that waits for ever for a Claude Code that says
    // nothing, and a late answer read as the answer to something else.
    #[tokio::test]
    async fn silence_ends_a_request_and_a_late_answer_is_dropped() {
        let (link, mut events, mut claude) = pair();
        let limit = Duration::from_millis(50);
        assert_eq!(
            link.ask("interrupt", Map::new(), limit).await,
            Err(Failed::Silent)
        );
        let id = claude.hear().await["request_id"].clone();
        claude.say(yes(&id, Value::Null)).await;
        claude.say(json!({ "type": "result" })).await;
        assert_eq!(
            next(&mut events).await,
            Event::Message(json!({ "type": "result" }))
        );
    }

    // Prevents: Claude Code standing still for ever at a question iii cannot
    // show, and a permission question answered by anybody but the person.
    #[tokio::test]
    async fn only_what_iii_shows_reaches_the_conversation() {
        let (link, mut events, mut claude) = pair();
        let asks = |id: &str, subtype: &str| {
            json!({
                "type": "control_request",
                "request_id": id,
                "request": { "subtype": subtype },
            })
        };
        claude.say(asks("a", "made_up_later")).await;
        let refused = claude.hear().await;
        assert_eq!(refused["response"]["subtype"], "error", "{refused}");
        assert_eq!(refused["response"]["request_id"], "a");
        claude.say(asks("b", "can_use_tool")).await;
        assert_eq!(
            next(&mut events).await,
            Event::Asked {
                id: "b".into(),
                request: json!({ "subtype": "can_use_tool" }),
            }
        );
        link.answer("b", Ok(json!({ "behavior": "allow" })))
            .unwrap();
        let answered = claude.hear().await;
        assert_eq!(answered["response"]["request_id"], "b");
        assert_eq!(answered["response"]["response"]["behavior"], "allow");
        claude
            .say(json!({ "type": "control_cancel_request", "request_id": "b" }))
            .await;
        assert_eq!(next(&mut events).await, Event::Withdrawn { id: "b".into() });
    }

    // Prevents: a request that hangs because Claude Code ended under it, or
    // before it.
    #[tokio::test]
    async fn the_end_answers_every_request_and_comes_last() {
        let (link, mut events, mut claude) = pair();
        let under_way = {
            let link = link.clone();
            tokio::spawn(async move { link.ask("interrupt", Map::new(), SOON).await })
        };
        claude.hear().await;
        // The last line has no newline: the program died while it wrote.
        claude
            .says
            .write_all(b"{\"type\":\"result\"}")
            .await
            .unwrap();
        drop(claude);
        assert_eq!(under_way.await.unwrap(), Err(Failed::Gone));
        assert_eq!(
            next(&mut events).await,
            Event::Message(json!({ "type": "result" }))
        );
        assert_eq!(next(&mut events).await, Event::Ended);
        assert_eq!(
            link.ask("interrupt", Map::new(), SOON).await,
            Err(Failed::Gone)
        );
    }

    #[tokio::test]
    async fn a_broken_input_ends_the_link_even_while_output_stays_open() {
        let (reader, mut output) = tokio::io::duplex(1024);
        let (writer, mut input) = tokio::io::duplex(1024);
        let (link, mut events) = connect(reader, writer);
        let pending = link.ask("interrupt", Map::new(), SOON);
        let mut line = String::new();
        BufReader::new(&mut input)
            .read_line(&mut line)
            .await
            .unwrap();
        output.write_all(b"{\"type\":\"result\"}\n").await.unwrap();
        assert_eq!(
            next(&mut events).await,
            Event::Message(json!({"type":"result"}))
        );
        drop(input);
        link.write(json!({"type":"user"})).unwrap();
        // What it says after the write failed still counts.
        tokio::time::sleep(Duration::from_millis(100)).await;
        output.write_all(b"{\"type\":\"system\"}\n").await.unwrap();
        assert_eq!(
            next(&mut events).await,
            Event::Message(json!({"type":"system"}))
        );
        assert_eq!(pending.await, Err(Failed::Gone));
        assert!(link.ended());
        assert_eq!(next(&mut events).await, Event::Ended);
        assert_eq!(events.recv().await, None);
        assert_eq!(
            link.ask("interrupt", Map::new(), SOON).await,
            Err(Failed::Gone)
        );
    }

    // Prevents: a message lost because the input closed over it.
    #[tokio::test]
    async fn closing_comes_after_what_was_handed_over() {
        let (link, _events, mut claude) = pair();
        link.write(json!({ "n": 1 })).unwrap();
        link.write(json!({ "n": 2 })).unwrap();
        link.close();
        assert_eq!(claude.hear().await["n"], 1);
        assert_eq!(claude.hear().await["n"], 2);
        let end = tokio::time::timeout(SOON, claude.hears.next_line()).await;
        assert_eq!(end.unwrap().unwrap(), None);
    }
}
