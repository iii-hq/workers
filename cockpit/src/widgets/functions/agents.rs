//! What agents call: the guide, and the widgets of their own conversation.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{About, Book};
use crate::widgets::caller::Caller;
use crate::widgets::error::{Res, bad, codes, refuse};
use crate::widgets::guide;
use crate::widgets::shelf::{Place, Trouble, Widget};
use crate::widgets::worker::{Can, Worker, Writing};

pub const WRITE: &str = "cockpit::widgets::write";
pub const READ: &str = "cockpit::widgets::read";

pub fn write_down(book: &mut impl Book) {
    book.function(
        About {
            id: "cockpit::widgets::guide",
            title: "Read how to write a widget",
            says: "How to write a widget for the person: when one beats words, the file, its functions, what it looks \
like, three examples. Read it before your first cockpit::widgets::write. With `of`, the props of the components you \
name.",
            agents: true,
        },
        guide,
    );
    book.function(
        About {
            id: WRITE,
            title: "Show a widget",
            says: "Shows the person a widget in this conversation: one TSX file of @iii-dev/native-ui, checked and \
compiled here. A mistake comes back with its line and what to do. `calls` and `observes` are all the functions it \
reaches. With `widget_id` and the `version` you read, writes it again in place. cockpit::widgets::guide says how.",
            agents: true,
        },
        write,
    );
    book.function(
        About {
            id: READ,
            title: "Read a widget",
            says: "A widget of this conversation: its source, its version, its functions, and what went wrong with it \
on the person's screen, if something did.",
            agents: true,
        },
        read,
    );
    book.function(
        About {
            id: "cockpit::widgets::list",
            title: "List the widgets",
            says: "The widgets of this conversation, the last written first, without their sources.",
            agents: true,
        },
        list,
    );
    book.function(
        About {
            id: "cockpit::widgets::remove",
            title: "Remove a widget",
            says: "Removes a widget of this conversation, with all its versions. One that the person keeps somewhere \
stays.",
            agents: true,
        },
        remove,
    );
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GuideRequest {
    /// Components, functions or types of the SDK, by name: `["Chart", "iii"]`.
    /// `["components"]` lists them all, `["icons"]` the icons, and `["page"]`
    /// is how a page is written.
    #[serde(default)]
    pub of: Vec<String>,
    /// Your conversation, only if you run outside iii: what
    /// `printenv III_SESSION_ID` prints, written out.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GuideResponse {
    pub text: String,
}

async fn guide(_: Arc<Worker>, _: Caller, req: GuideRequest) -> Res<GuideResponse> {
    let text = match req.of.as_slice() {
        [] => guide::TEXT.clone(),
        names => guide::of(names)?,
    };
    Ok(GuideResponse { text })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteRequest {
    /// Your conversation, only if you run outside iii: what
    /// `printenv III_SESSION_ID` prints, written out.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The widget to write again. Without it, a new one.
    #[serde(default)]
    pub widget_id: Option<String>,
    /// The version you read, with `widget_id`.
    #[serde(default)]
    pub version: Option<u32>,
    /// What the person calls it, up to 60 characters. Drawn above it.
    #[serde(default)]
    pub title: Option<String>,
    /// What it shows, in a sentence or two, up to 400 characters: read aloud,
    /// searched, and shown where the widget can't be.
    #[serde(default)]
    pub text: Option<String>,
    /// The whole TSX file, up to 64 KiB, ending with
    /// `export default function Main() { … }`.
    pub source: String,
    /// The functions it calls, by their ids. Up to 24. None: a drawing.
    #[serde(default)]
    pub calls: Option<Vec<String>>,
    /// The functions it observes, by their ids. Up to 8.
    #[serde(default)]
    pub observes: Option<Vec<String>>,
    /// Where it was made to be drawn. Leave it out for the conversation.
    /// `["page"]`: a page beside it, for which `cockpit::widgets::guide` has
    /// `{ of: ["page"] }`. Another only when the person asked for it.
    #[serde(default)]
    pub places: Option<Vec<Place>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    pub widget_id: String,
    /// Send it with the next write of this widget.
    pub version: u32,
    pub title: String,
    /// Where it is drawn.
    // The app reads it here: a change may leave it out.
    pub places: Vec<Place>,
    /// What the person is told that it can do.
    pub can: Vec<Can>,
    /// It was written, and these deserve a look.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

async fn write(worker: Arc<Worker>, caller: Caller, req: WriteRequest) -> Res<WriteResponse> {
    let session_id = caller
        .session
        .ok_or_else(|| bad("`session_id` says whose widget this is"))?;
    let written = worker
        .write(Writing {
            session_id,
            widget_id: req.widget_id,
            version: req.version,
            title: req.title,
            text: req.text,
            source: req.source,
            calls: req.calls,
            observes: req.observes,
            places: req.places,
        })
        .await?;
    Ok(WriteResponse {
        version: written.widget.version(),
        widget_id: written.widget.id,
        title: written.widget.title,
        places: written.widget.places,
        can: written.can,
        warnings: written.warnings,
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub widget_id: String,
    /// An older one: the last three are here. Unless said, the one there is.
    #[serde(default)]
    pub version: Option<u32>,
    /// Your conversation, only if you run outside iii: what
    /// `printenv III_SESSION_ID` prints, written out.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadResponse {
    #[serde(flatten)]
    pub widget: Row,
    /// The version `source` is.
    pub of_version: u32,
    pub source: String,
}

/// A widget, without its source.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Row {
    pub widget_id: String,
    pub session_id: String,
    pub version: u32,
    pub title: String,
    pub text: String,
    pub calls: Vec<String>,
    pub observes: Vec<String>,
    pub places: Vec<Place>,
    pub written_ms: i64,
    /// The person keeps it on the Dashboard: only they remove it. It goes with its
    /// conversation all the same.
    pub kept: bool,
    /// What went wrong with this version on the person's screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
}

impl From<Widget> for Row {
    fn from(widget: Widget) -> Self {
        Self {
            version: widget.version(),
            written_ms: widget.now().written_ms,
            kept: widget.dashboard.is_some(),
            widget_id: widget.id,
            session_id: widget.session_id,
            title: widget.title,
            text: widget.text,
            calls: widget.calls,
            observes: widget.observes,
            places: widget.places,
            trouble: widget.trouble,
        }
    }
}

/// The widget, when it is the caller's.
async fn own(worker: &Worker, caller: &Caller, id: String) -> Res<Widget> {
    let widget = worker.shelf(move |shelf| shelf.get(&id)).await?;
    match caller.owns(&widget.session_id) {
        true => Ok(widget),
        false => Err(refuse(
            codes::NOT_YOURS,
            "this widget is another conversation's",
        )),
    }
}

async fn read(worker: Arc<Worker>, caller: Caller, req: ReadRequest) -> Res<ReadResponse> {
    let widget = own(&worker, &caller, req.widget_id).await?;
    let (id, version) = (widget.id.clone(), req.version.unwrap_or(widget.version()));
    let source = worker
        .shelf(move |shelf| shelf.source(&id, Some(version)))
        .await?;
    Ok(ReadResponse {
        widget: widget.into(),
        of_version: version,
        source,
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRequest {
    /// Your conversation, only if you run outside iii: what
    /// `printenv III_SESSION_ID` prints, written out.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub widgets: Vec<Row>,
}

async fn list(worker: Arc<Worker>, caller: Caller, _: ListRequest) -> Res<ListResponse> {
    if caller.agent && caller.session.is_none() {
        return Err(bad("this call doesn't say its conversation"));
    }
    let widgets = worker
        .shelf(move |shelf| Ok(shelf.list(caller.session.as_deref())))
        .await?;
    Ok(ListResponse {
        widgets: widgets.into_iter().map(Row::from).collect(),
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRequest {
    pub widget_id: String,
    /// Your conversation, only if you run outside iii: what
    /// `printenv III_SESSION_ID` prints, written out.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveResponse {
    pub removed: bool,
}

async fn remove(worker: Arc<Worker>, caller: Caller, req: RemoveRequest) -> Res<RemoveResponse> {
    let widget = own(&worker, &caller, req.widget_id).await?;
    if caller.agent && widget.dashboard.is_some() {
        let why = "the person keeps this widget on the Dashboard: only they remove it";
        return Err(refuse(codes::FORBIDDEN, why));
    }
    worker.remove(widget.id).await?;
    Ok(RemoveResponse { removed: true })
}
