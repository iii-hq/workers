//! A Server-Sent Events reader that stays: it opens an iii cloud stream as the
//! connected credential, hands over event by event, and when the connection
//! drops it opens again with `Last-Event-ID`. Nothing here reads on a timer to
//! learn something new: a wait is only the rest between two connection attempts.

use serde_json::Value;

use crate::ctx::Ctx;
use crate::error::cut;

/// One event of the stream: its `id:`, its `event:` name and its JSON `data:`.
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: Value,
}

impl SseEvent {
    /// The event's type: the `type` of its data, else its `event:` name.
    pub fn kind(&self) -> &str {
        self.data
            .get("type")
            .and_then(Value::as_str)
            .or(self.event.as_deref())
            .unwrap_or_default()
    }
}

/// Bytes in, events out. A chunk can end mid-line or mid-character; an event
/// ends at its blank line; `:` lines are comments; data that is not JSON is dropped.
#[derive(Default)]
pub struct SseParser {
    pending: Vec<u8>,
    id: Option<String>,
    event: Option<String>,
    data: Vec<String>,
}

impl SseParser {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(at) = self.pending.iter().position(|b| *b == b'\n') {
            let raw: Vec<u8> = self.pending.drain(..=at).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                let data = self.data.join("\n");
                self.data.clear();
                let event = self.event.take();
                if let Ok(data) = serde_json::from_str::<Value>(&data) {
                    out.push(SseEvent {
                        id: self.id.clone(),
                        event,
                        data,
                    });
                }
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "id" => self.id = Some(value.to_string()),
                "event" => self.event = Some(value.to_string()),
                "data" => self.data.push(value.to_string()),
                _ => {}
            }
        }
        out
    }
}

/// How long a connection may stay silent before it is taken for dead: the cloud
/// sends a `ping` or `heartbeat` every 15 s.
const SILENCE: u64 = 45;
/// Connection attempts in a row without one event, before the stream is given up.
const GIVE_UP_AFTER: u32 = 8;

impl Ctx {
    /// Read `path` (with `query`) until `on_event` says stop, the cloud refuses
    /// it, or it cannot be reached. Returns why it ended:
    /// `stream_ended`, `not_connected`, `not_allowed`, `not_found`, `error` (another refusal, which
    /// asking again does not change) or `unreachable`.
    pub async fn follow_sse(
        &self,
        path: &str,
        query: &[(String, String)],
        on_event: impl FnMut(SseEvent) -> bool,
    ) -> &'static str {
        self.follow_sse_from(path, query, None, on_event).await
    }

    /// Like `follow_sse`, resuming after the event `since` (sent as `Last-Event-ID` on the
    /// first connection too): for a stream that is opened again after it ended.
    pub async fn follow_sse_from(
        &self,
        path: &str,
        query: &[(String, String)],
        since: Option<String>,
        mut on_event: impl FnMut(SseEvent) -> bool,
    ) -> &'static str {
        // The shared client has a whole-request timeout; a stream has none.
        let Ok(http) = reqwest::Client::builder()
            .connect_timeout(self.secs(10))
            .user_agent(concat!("iii-cloud-worker/", env!("CARGO_PKG_VERSION")))
            .build()
        else {
            return "unreachable";
        };
        let mut last_id = since;
        let mut failures = 0u32;
        loop {
            let Ok(cred) = self.credential().await else {
                return "not_connected";
            };
            let cfg = self.config().await;
            let mut request = http
                .get(format!("{}{path}", cfg.api_base()))
                .bearer_auth(&cred.token)
                .header("Accept", "text/event-stream")
                .query(query);
            if let Some(id) = &last_id {
                request = request.header("Last-Event-ID", id);
            }
            match request.send().await {
                Ok(mut response) if response.status().is_success() => {
                    let mut parser = SseParser::default();
                    // Closed, broken or silent: open again from the last id.
                    while let Ok(Ok(Some(chunk))) =
                        tokio::time::timeout(self.secs(SILENCE), response.chunk()).await
                    {
                        for event in parser.push(&chunk) {
                            failures = 0;
                            if event.id.is_some() {
                                last_id = event.id.clone();
                            }
                            if !on_event(event) {
                                return "stream_ended";
                            }
                        }
                    }
                }
                Ok(response) => match response.status().as_u16() {
                    401 | 403 => return "not_allowed",
                    404 => return "not_found",
                    status @ (408 | 425 | 429 | 500..) => {
                        tracing::debug!(status, path = %cut(path, 120), "stream refused, trying again")
                    }
                    status => {
                        tracing::warn!(status, path = %cut(path, 120), "stream refused");
                        return "error";
                    }
                },
                Err(e) => {
                    tracing::debug!(error = %e.without_url(), "stream not reached, trying again")
                }
            }
            failures += 1;
            if failures >= GIVE_UP_AFTER {
                return "unreachable";
            }
            tokio::time::sleep(self.secs(1 << failures.min(5))).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_come_out_whole_whatever_the_chunks() {
        let wire = "id: 7\nevent: line\ndata: {\"type\":\"line\",\ndata:  \"n\":1}\n\n: comment\nid: 8\ndata: {\"type\":\"heartbeat\"}\r\n\r\n";
        let mut p = SseParser::default();
        let mut got = Vec::new();
        // One byte at a time: the worst chunking.
        for b in wire.as_bytes() {
            got.extend(p.push(&[*b]));
        }
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].id.as_deref(), Some("7"));
        assert_eq!(got[0].event.as_deref(), Some("line"));
        // Multi-line data joins with a newline, which JSON takes as whitespace.
        assert_eq!(got[0].data, json!({"type": "line", "n": 1}));
        assert_eq!(got[1].id.as_deref(), Some("8"));
        assert_eq!(got[1].kind(), "heartbeat");
    }

    #[test]
    fn data_that_is_not_json_is_dropped() {
        let mut p = SseParser::default();
        let got = p.push(b"data: nope\n\ndata: {\"type\":\"end\"}\n\n");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind(), "end");
    }
}
