//! What the iii app calls. Agents are refused all of it.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::agents::Row;
use super::{About, Book};
use crate::dashboard::context::given;
use crate::widgets::broker::{Asked, At};
use crate::widgets::bundles::Bundle;
use crate::widgets::caller::Caller;
use crate::widgets::error::{Res, bad};
use crate::widgets::others::Called;
use crate::widgets::shelf::{Chosen, Place};
use crate::widgets::worker::{Can, These, Worker};

/// The one function that a widget's own script reaches by itself.
pub const CALL: &str = "widget::call";
/// Longer than this, it names no touch and no question.
const LONGEST_NAME: usize = 200;

pub fn write_down(book: &mut impl Book) {
    book.function(
        About {
            id: "cockpit::widgets::open",
            title: "Open a widget",
            says: "Internal: the iii app opens a widget to draw it. Answers with the script to run, what the person \
is told that it can do, and a `pass` that goes with each widget::call and widget::feed, and never into the script.",
            agents: false,
        },
        open,
    );
    book.function(
        About {
            id: "cockpit::widgets::kept",
            title: "List what is on the Dashboard",
            says: "Internal: the widgets on the person's Dashboard that go when some conversations are deleted, or when \
the archive is emptied. The iii app names them before it asks for that.",
            agents: false,
        },
        kept,
    );
    book.function(
        About {
            id: "cockpit::widgets::context",
            title: "Choose a widget for the Context",
            says: "Internal: the person puts a widget in the Context of its conversation or takes it out, and has it \
whole or as one line there. What is left out stays, null takes a choice back. Eight at most are there: one more takes \
the place of the agent's oldest, and of the person's oldest when all are theirs.",
            agents: false,
        },
        context,
    );
    book.function(
        About {
            id: "cockpit::widgets::report",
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
    /// Where it is drawn. On the Dashboard only what the person keeps there opens.
    #[serde(default)]
    pub place: At,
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
    /// Only on the Dashboard: the conversation that is in the archive, its own or
    /// the one that its own was started from. It goes on reading and observing,
    /// and changes nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<String>,
}

async fn open(worker: Arc<Worker>, _: Caller, req: OpenRequest) -> Res<OpenResponse> {
    let opened = worker.open(req.widget_id, req.place).await?;
    let pushed = worker.pushed(&opened.widget.id);
    Ok(OpenResponse {
        pass: opened.pass,
        bundle: Bundle::of(opened.widget.now()),
        catalog: opened.widget.now().catalog,
        can: opened.can,
        archived: opened.archived,
        widget: Row::of(opened.widget, pushed.map(|pushed| pushed.told())),
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeptRequest {
    /// With the ones that were started from them.
    #[serde(default)]
    pub session_ids: Vec<String>,
    /// Instead, all that are in the archive.
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct KeptResponse {
    /// The newest first.
    pub widgets: Vec<OnDashboard>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OnDashboard {
    pub widget_id: String,
    pub session_id: String,
    pub title: String,
}

async fn kept(worker: Arc<Worker>, _: Caller, req: KeptRequest) -> Res<KeptResponse> {
    let these = match req.archived {
        true => These::Archived,
        false => These::Named(req.session_ids.into_iter().collect()),
    };
    let widgets = worker.on_dashboard(these).await?;
    let widgets = widgets.into_iter().map(|widget| OnDashboard {
        widget_id: widget.id,
        session_id: widget.session_id,
        title: widget.title,
    });
    Ok(KeptResponse {
        widgets: widgets.collect(),
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContextRequest {
    pub widget_id: String,
    /// Whether it is there.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<bool>")]
    pub shown: Option<Option<bool>>,
    /// Whether it is whole, or one line.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<bool>")]
    pub open: Option<Option<bool>>,
}

/// As cockpit::widgets::list has it from now on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContextResponse {
    pub context: Chosen,
    pub places: Vec<Place>,
}

async fn context(worker: Arc<Worker>, _: Caller, req: ContextRequest) -> Res<ContextResponse> {
    let widget = worker.choose(req.widget_id, req.shown, req.open).await?;
    Ok(ContextResponse {
        context: widget.context,
        places: widget.told_places(),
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
    /// From cockpit::widgets::open. The app's word, as `tap` and `yes` are.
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
