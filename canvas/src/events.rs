//! What others can observe: that a canvas changed, and that notes were sent.
//!
//! Each is a private function that returns the event it is called with, so
//! that an observer gets it as the call's input and output, as
//! `state::on-changed` does.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::folder::notes::notes_wait;
use crate::folder::{Event, What};
use crate::functions::{Spec, event_schema};
use crate::words::one_line;
use crate::worker::Worker;

pub const ON_CHANGE: &str = "canvas::on-change";
pub const ON_NOTES: &str = "canvas::on-notes";

const ON_CHANGE_TITLE: &str = "A canvas changed";
const ON_NOTES_TITLE: &str = "Notes were sent";
const ON_CHANGE_ABOUT: &str = "One call each time something of a canvas changes. Observe it and filter on \
     input.canvas_id or input.what; canvas::get says how the canvas is now. Private: only the canvas worker calls it.";
const ON_NOTES_ABOUT: &str = "One call when a person sends notes on a canvas. While its agent draws, the call comes \
     when its turn ends, unless it read them before. `read` is the call that reads them. Observe it and filter on input.canvas_id. Private: \
     only the canvas worker calls it.";

/// Something of a canvas changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeEvent {
    pub canvas_id: String,
    /// The round being drawn, if one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    pub what: What,
}

/// Notes wait for the agent of a canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotesEvent {
    pub canvas_id: String,
    pub round: u32,
    /// How many notes.
    pub count: usize,
    /// What people call the canvas: a name, which asks nothing of anybody.
    pub title: String,
    /// What to do, in a line, for the agent.
    pub text: String,
    /// The call that reads them, ready to make.
    pub read: ReadCall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadCall {
    pub function_id: String,
    pub payload: ReadPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadPayload {
    pub canvas_id: String,
    pub round: u32,
}

/// For the catalog.
pub fn specs() -> Vec<Spec> {
    vec![
        Spec {
            function_id: ON_CHANGE,
            title: ON_CHANGE_TITLE,
            description: ON_CHANGE_ABOUT,
            request_schema: event_schema::<ChangeEvent>(),
            response_schema: event_schema::<ChangeEvent>(),
        },
        Spec {
            function_id: ON_NOTES,
            title: ON_NOTES_TITLE,
            description: ON_NOTES_ABOUT,
            request_schema: event_schema::<NotesEvent>(),
            response_schema: event_schema::<NotesEvent>(),
        },
    ]
}

struct Emitter {
    iii: Arc<IIIClient>,
    on_change: FunctionRef,
    on_notes: FunctionRef,
}

fn event_function<T: JsonSchema>(
    iii: &IIIClient,
    id: &str,
    title: &str,
    about: &str,
) -> FunctionRef {
    let format = json!(event_schema::<T>());
    iii.register_function(
        id,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(about)
            .metadata(json!({ "title": title }))
            .request_format(format.clone())
            .response_format(format)
            .private(),
    )
}

impl Emitter {
    async fn emit(&self, event: Event) {
        let (function, id, payload) = match event {
            Event::Changed {
                canvas_id,
                round,
                what,
            } => (
                &self.on_change,
                ON_CHANGE,
                json!(ChangeEvent {
                    canvas_id,
                    round,
                    what,
                }),
            ),
            Event::Notes {
                canvas_id,
                title,
                round,
                count,
            } => (
                &self.on_notes,
                ON_NOTES,
                json!(NotesEvent {
                    text: notes_wait(&canvas_id, round, count),
                    round,
                    count,
                    title: one_line(&title, 80),
                    read: ReadCall {
                        function_id: "canvas::notes::read".to_string(),
                        payload: ReadPayload {
                            canvas_id: canvas_id.clone(),
                            round,
                        },
                    },
                    canvas_id,
                }),
            ),
        };
        if !function.is_observed() {
            return;
        }
        let call = CallRequest {
            function_id: id.to_string(),
            payload,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = self.iii.call(call).await {
            tracing::warn!(function_id = id, %error, "an event wasn't told");
        }
    }
}

/// Registers both, and tells of everything that happens from now on.
pub fn register(iii: &Arc<IIIClient>, worker: &Arc<Worker>) {
    let emitter = Emitter {
        iii: iii.clone(),
        on_change: event_function::<ChangeEvent>(iii, ON_CHANGE, ON_CHANGE_TITLE, ON_CHANGE_ABOUT),
        on_notes: event_function::<NotesEvent>(iii, ON_NOTES, ON_NOTES_TITLE, ON_NOTES_ABOUT),
    };
    let mut events = worker.events();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => emitter.emit(event).await,
                Err(RecvError::Lagged(missed)) => tracing::warn!(missed, "events weren't told"),
                Err(RecvError::Closed) => return,
            }
        }
    });
}
