//! One subscription. Never resume an interrupted stream without filling
//! the gap. A new process can resume the session on the next message.
use reqwest::Response;
use serde_json::Value;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

use super::acp::Refusal;
use super::server::{Server, lost};
use crate::rpc::MAX_FRAME_BYTES;

const SILENCE: Duration = Duration::from_secs(45);

pub(super) struct Events {
    response: Response,
    last: Instant,
    buffer: Vec<u8>,
    start: usize,
    data: Vec<u8>,
}

impl Events {
    pub(super) async fn subscribe(response: Response, server: &Server) -> Result<Self, Refusal> {
        let mut stream = Self {
            response,
            last: Instant::now(),
            buffer: Vec::new(),
            start: 0,
            data: Vec::new(),
        };
        let first = stream.next(server).await?;
        if first["type"] != "server.connected" {
            return Err(lost());
        }
        Ok(stream)
    }

    /// Cancellation safe: an ACP request may arrive halfway through a frame.
    pub(super) async fn next(&mut self, server: &Server) -> Result<Value, Refusal> {
        loop {
            while let Some(n) = self.buffer[self.start..].iter().position(|b| *b == b'\n') {
                let line = &self.buffer[self.start..self.start + n];
                self.start += n + 1;
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                if line.is_empty() && !self.data.is_empty() {
                    let event = server.decode(&self.data)?;
                    self.data.clear();
                    self.last = Instant::now();
                    return Ok(event);
                }
                if let Some(value) = line.strip_prefix(b"data:") {
                    self.data.extend_from_slice(value);
                    self.data.push(b'\n');
                } else if line.starts_with(b":") {
                    self.last = Instant::now();
                }
            }
            self.buffer.drain(..self.start);
            self.start = 0;
            let bytes = timeout_at(self.last + SILENCE, self.response.chunk())
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .ok_or_else(lost)?;
            if self.buffer.len() + self.data.len() + bytes.len() > MAX_FRAME_BYTES {
                return Err(lost());
            }
            self.buffer.extend_from_slice(&bytes);
        }
    }
}
