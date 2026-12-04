//! Writes router `AssistantMessageEvent` frames: thinking and text blocks,
//! then any function calls, then one terminal `done` or `error`.

use std::sync::Arc;

use llm_router::chat::relay::FrameSink;
use llm_router::chat::synthesize::empty_partial;
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{
    AssistantMessageEvent, ErrorDetails, ErrorKind, StopReason, Usage,
};
use llm_router::types::messages::AssistantMessage;
use serde_json::{Map, Value};
use tokio::sync::watch;

use crate::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Text,
    Thinking,
}

pub struct Frames {
    sink: Arc<dyn FrameSink>,
    model: String,
    provider: String,
    warnings: Vec<String>,
    content: Vec<ContentBlock>,
    /// The kind of the last block of `content` while it still takes deltas.
    open: Option<BlockKind>,
    started: bool,
    terminal: bool,
    transport_failed: bool,
    /// Fired when a write fails: the caller is gone, so the turn stops.
    gone: Arc<watch::Sender<bool>>,
}

impl Frames {
    pub fn new(
        sink: Arc<dyn FrameSink>,
        model: &str,
        provider: &str,
        gone: Arc<watch::Sender<bool>>,
    ) -> Self {
        Self {
            sink,
            model: model.into(),
            provider: provider.into(),
            warnings: Vec::new(),
            content: Vec::new(),
            open: None,
            started: false,
            terminal: false,
            transport_failed: false,
            gone,
        }
    }

    pub fn ping(&mut self) {
        if !self.terminal {
            self.send(&AssistantMessageEvent::Ping);
        }
    }

    pub fn warn(&mut self, warning: String) {
        self.warnings.push(warning);
    }

    pub fn text(&mut self, delta: &str) {
        self.block(BlockKind::Text, delta);
    }

    pub fn thinking(&mut self, delta: &str) {
        self.block(BlockKind::Thinking, delta);
    }

    pub fn end_block(&mut self) {
        if !self.terminal {
            self.close_block();
        }
    }

    /// One complete call: the arguments are known up front, so they go out as a single delta.
    pub fn function_call(&mut self, id: &str, function_id: &str, args: Map<String, Value>) {
        if self.terminal {
            return;
        }
        self.start();
        self.close_block();
        self.content.push(ContentBlock::FunctionCall {
            id: id.into(),
            function_id: function_id.into(),
            arguments: Value::Object(Map::new()),
        });
        let partial = self.message(StopReason::FunctionCall);
        self.send(&AssistantMessageEvent::FunctioncallStart { partial });
        let args = Value::Object(args);
        self.send(&AssistantMessageEvent::FunctioncallDelta {
            partial: None,
            delta: args.to_string(),
            id: id.into(),
            arguments_preview: None,
        });
        if let Some(ContentBlock::FunctionCall { arguments, .. }) = self.content.last_mut() {
            *arguments = args;
        }
        let partial = self.message(StopReason::FunctionCall);
        self.send(&AssistantMessageEvent::FunctioncallEnd { partial });
    }

    pub fn finish(&mut self, stop_reason: StopReason, usage: Option<Usage>) {
        if self.terminal {
            return;
        }
        self.start();
        self.close_block();
        let mut message = self.message(stop_reason);
        if let Some(usage) = usage.filter(has_counts) {
            message.usage = Some(usage.clone());
            self.send(&AssistantMessageEvent::Usage { usage });
        }
        self.send(&AssistantMessageEvent::Stop {
            stop_reason,
            error_message: None,
            error_kind: None,
        });
        self.send(&AssistantMessageEvent::Done { message });
        self.terminal = true;
    }

    /// An error before `start` stays retryable by the router; after it, it is
    /// final. `details` says what `kind` cannot, such as a usage limit.
    pub fn error(&mut self, message: &str, kind: ErrorKind, details: Option<ErrorDetails>) {
        if self.terminal {
            return;
        }
        self.close_block();
        let partial = AssistantMessage {
            error_details: details,
            ..self.message(StopReason::Error)
        };
        self.send(&AssistantMessageEvent::error(partial, kind, message));
        self.terminal = true;
    }

    fn block(&mut self, kind: BlockKind, delta: &str) {
        if delta.is_empty() || self.terminal {
            return;
        }
        self.start();
        if self.open != Some(kind) {
            self.close_block();
            self.open = Some(kind);
            self.content.push(match kind {
                BlockKind::Text => ContentBlock::Text {
                    text: String::new(),
                },
                BlockKind::Thinking => ContentBlock::Thinking {
                    text: String::new(),
                    signature: None,
                },
            });
            let partial = self.message(StopReason::End);
            self.send(&match kind {
                BlockKind::Text => AssistantMessageEvent::TextStart { partial },
                BlockKind::Thinking => AssistantMessageEvent::ThinkingStart { partial },
            });
        }
        if let Some(ContentBlock::Text { text } | ContentBlock::Thinking { text, .. }) =
            self.content.last_mut()
        {
            text.push_str(delta);
        }
        let delta = delta.to_string();
        self.send(&match kind {
            BlockKind::Text => AssistantMessageEvent::TextDelta {
                partial: None,
                delta,
            },
            BlockKind::Thinking => AssistantMessageEvent::ThinkingDelta {
                partial: None,
                delta,
            },
        });
    }

    fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let partial = self.message(StopReason::End);
        self.send(&AssistantMessageEvent::Start { partial });
    }

    fn close_block(&mut self) {
        let Some(kind) = self.open.take() else {
            return;
        };
        let partial = self.message(StopReason::End);
        self.send(&match kind {
            BlockKind::Text => AssistantMessageEvent::TextEnd { partial },
            BlockKind::Thinking => AssistantMessageEvent::ThinkingEnd { partial },
        });
    }

    fn message(&self, stop_reason: StopReason) -> AssistantMessage {
        AssistantMessage {
            content: self.content.clone(),
            stop_reason,
            warnings: (!self.warnings.is_empty()).then(|| self.warnings.clone()),
            ..empty_partial(&self.model, &self.provider, now_ms())
        }
    }

    fn send(&mut self, event: &AssistantMessageEvent) {
        if self.transport_failed {
            return;
        }
        let Ok(frame) = serde_json::to_string(event) else {
            return;
        };
        if self.sink.send(&frame).is_err() {
            self.transport_failed = true;
            self.gone.send_replace(true);
        }
    }
}

fn has_counts(usage: &Usage) -> bool {
    usage.input.is_some()
        || usage.output.is_some()
        || usage.cache_read.is_some()
        || usage.cache_write.is_some()
        || usage.reasoning.is_some()
        || usage.cost_usd.is_some()
}
