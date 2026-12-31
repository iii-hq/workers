//! What the iii app calls. Agents are refused all of it.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::agents::Row;
use super::{About, Book};
use crate::broker::Asked;
use crate::bundles::Bundle;
use crate::caller::Caller;
use crate::error::{Res, bad};
use crate::others::Called;
use crate::worker::{Can, Worker};

/// The one function that a widget's own script reaches by itself.
pub const CALL: &str = "widget::call";
/// Longer than this, it names no touch and no question.
const LONGEST_NAME: usize = 200;

pub fn write_down(book: &mut impl Book) {
    book.function(
        About {
            id: "widgets::open",
            title: "Open a widget",
            says: "Internal: the iii app opens a widget to draw it. Answers with the script to run, what the person \
is told that it can do, and a `pass` that goes with each widget::call and widget::feed, and never into the script.",
            agents: false,
        },
        open,
    );
    book.function(
        About {
            id: "widgets::keep",
            title: "Keep a widget",
            says: "Internal: the iii app says that a widget is kept somewhere, a Dashboard for example, or no longer \
is. A kept widget stays when its conversation goes.",
            agents: false,
        },
        keep,
    );
    book.function(
        About {
            id: "widgets::report",
            title: "Report a widget that failed",
            says: "Internal: the iii app says that a widget failed on the person's screen. Its agent is told once \
for a version: while it works by itself, else when the person asks for it (`tell`).",
            agents: false,
        },
        report,
    );
    book.function(
        About {
            id: CALL,
            title: "Do what a widget asks",
            says: "Internal: a call of a widget that an agent wrote, made with the rules of its conversation. The iii \
app fills in the pass and the touch: neither ever comes from the script.",
            agents: false,
        },
        call,
    );
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    pub widget_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenResponse {
    #[serde(flatten)]
    pub widget: Row,
    pub pass: String,
    pub bundle: Bundle,
    /// The catalogue that the app needs to draw it: that of the newest of the
    /// SDK's pieces that it uses.
    pub catalog: u32,
    pub can: Vec<Can>,
}

async fn open(worker: Arc<Worker>, _: Caller, req: OpenRequest) -> Res<OpenResponse> {
    let opened = worker.open(req.widget_id).await?;
    Ok(OpenResponse {
        pass: opened.pass,
        bundle: Bundle::of(opened.widget.now()),
        catalog: opened.widget.now().catalog,
        can: opened.can,
        widget: opened.widget.into(),
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepRequest {
    pub widget_id: String,
    /// The keeper's own name for the place: `home/<view>/<cell>`.
    pub r#where: String,
    pub kept: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct KeepResponse {
    /// Somebody keeps it, here or elsewhere.
    pub kept: bool,
}

async fn keep(worker: Arc<Worker>, _: Caller, req: KeepRequest) -> Res<KeepResponse> {
    let widget = worker
        .shelf(move |shelf| shelf.keep(&req.widget_id, &req.r#where, req.kept))
        .await?;
    Ok(KeepResponse {
        kept: !widget.kept.is_empty(),
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest {
    pub widget_id: String,
    /// The version that failed.
    pub version: u32,
    /// What the script threw, with its stack.
    pub error: String,
    /// The person asked to tell the agent, which starts its turn.
    #[serde(default)]
    pub tell: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReportResponse {
    /// The agent knows. `false`: it isn't at work, and nobody asked to tell it.
    pub told: bool,
}

async fn report(worker: Arc<Worker>, _: Caller, req: ReportRequest) -> Res<ReportResponse> {
    let told = worker
        .report(&req.widget_id, req.version, &req.error, req.tell)
        .await?;
    Ok(ReportResponse { told })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallRequest {
    /// From widgets::open. The app's word, as `tap` and `yes` are.
    pub pass: String,
    /// The function the script calls, as it says it.
    pub r#fn: String,
    /// What the script gives it.
    #[serde(default)]
    pub payload: Value,
    /// One touch of the person on this widget, by a name of the app's own that
    /// no other touch has. Only when the script called within 5 s of it.
    #[serde(default)]
    pub tap: Option<String>,
    /// The `ask_id` of this very call, which the person just allowed.
    #[serde(default)]
    pub yes: Option<String>,
}

async fn call(worker: Arc<Worker>, _: Caller, req: CallRequest) -> Res<Called> {
    let names = [
        Some(&req.pass),
        Some(&req.r#fn),
        req.tap.as_ref(),
        req.yes.as_ref(),
    ];
    if names
        .into_iter()
        .flatten()
        .any(|name| name.len() > LONGEST_NAME)
    {
        return Err(bad(
            "`pass`, `fn`, `tap` and `yes` are names, and one is too long",
        ));
    }
    worker
        .call(Asked {
            pass: req.pass,
            function_id: req.r#fn,
            payload: req.payload,
            tap: req.tap.filter(|tap| !tap.is_empty()),
            yes: req.yes,
        })
        .await
}
