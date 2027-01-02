//! What agents call: the guide, and the widgets of their own conversation.

use std::sync::Arc;

use iii_sdk::InputStream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{About, Book};
use crate::dashboard::context::given;
use crate::widgets::caller::Caller;
use crate::widgets::error::{Res, bad, codes, refuse};
use crate::widgets::guide;
use crate::widgets::pushed::{Progress, Push, State, Told};
use crate::widgets::shelf::{Chosen, Place, Trouble, Widget, now_ms};
use crate::widgets::worker::{Can, Commands, Counted, Worker, Writing};

pub const WRITE: &str = "cockpit::widgets::write";
pub const READ: &str = "cockpit::widgets::read";
pub const PUSH: &str = "cockpit::widgets::push";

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
            id: PUSH,
            title: "Push to a widget",
            says: "Gives a widget of this conversation what is new: `data` for its script, and what the app says of it \
itself. What is left out stays as it was, null takes it away. One state in one call, answered when it is kept. Without \
any of them it reads `stdin` until it ends, one state as JSON in each line. Starts no turn.",
            agents: true,
        },
        push,
    );
    book.function(
        About {
            id: READ,
            title: "Read a widget",
            says: "A widget of this conversation: its source, its version, its functions, and what went wrong with it \
on the person's screen, if something did, and the last of all that was pushed to it.",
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
    /// `["components"]` lists them all, `["icons"]` the icons. `["page"]` is how a
    /// page is written, and `["context"]` one that stays beside the conversation
    /// and is kept up to date.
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
    /// `{ of: ["page"] }`. `["context"]`: in the Context of this conversation,
    /// with `{ of: ["context"] }`. Another only when the person asked for it.
    #[serde(default)]
    pub places: Option<Vec<Place>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    pub widget_id: String,
    /// Its conversation: a script that pushes to it says both.
    pub session_id: String,
    /// Send it with the next write of this widget.
    pub version: u32,
    pub title: String,
    /// Where it is drawn. With `context` there is `message` too, for an app that
    /// has no widgets in the Context.
    // The app reads it here: a change may leave it out.
    pub places: Vec<Place>,
    /// What the person is told that it can do.
    pub can: Vec<Can>,
    /// Where the file uses `useData`: the commands that push to it from a script.
    /// Say none of its ids in another way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<Commands>,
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
        places: written.widget.told_places(),
        widget_id: written.widget.id,
        session_id: written.widget.session_id,
        title: written.widget.title,
        can: written.can,
        push: written.push,
        warnings: written.warnings,
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PushRequest {
    pub widget_id: String,
    /// The widget's conversation. From inside iii leave it out; a script says
    /// what cockpit::widgets::write answered.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Any JSON, up to 32 KiB, which the widget's script gets from `useData`. It
    /// takes the place of all of the last one.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Value")]
    pub data: Option<Option<Value>>,
    /// Plain text, up to 120 characters, for where the widget is one line.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<String>")]
    pub line: Option<Option<String>>,
    /// How far it is.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<Progress>")]
    pub progress: Option<Option<Progress>>,
    /// Only of something that goes on and ends. It stays as it was said last.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<State>")]
    pub state: Option<Option<State>>,
    /// While it runs: in how many seconds the next push comes, at the latest. From
    /// 10 to 3600, and 120 unless said. Past it the person reads that there is no
    /// news.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<u32>")]
    pub within_s: Option<Option<u32>>,
    /// Read only when none of the five above is there: each line has one or more
    /// of them, as JSON.
    #[serde(default)]
    pub stdin: Option<InputStream>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PushResponse {
    /// Of one state.
    One {
        /// When it was taken, by this worker's clock.
        at_ms: i64,
    },
    /// Of the lines of `stdin`, when they ended.
    Lines(Counted),
}

async fn push(worker: Arc<Worker>, caller: Caller, req: PushRequest) -> Res<PushResponse> {
    if caller.session.is_none() {
        return Err(bad("`session_id` says whose widget this is"));
    }
    let id = own(&worker, &caller, req.widget_id).await?.id;
    let slot = worker.shelf(move |shelf| {
        shelf.look(&id)?;
        shelf.slot(&id)
    });
    let slot = slot.await?;
    slot.call()?;
    let push = Push {
        data: req.data,
        line: req.line,
        progress: req.progress,
        state: req.state,
        within_s: req.within_s,
    };
    // `iii call` hands its stdin over with every call, also of one state.
    match req.stdin.filter(|_| push.says_nothing()) {
        Some(stdin) => Ok(PushResponse::Lines(worker.push_lines(&slot, stdin).await?)),
        None if push.says_nothing() => Err(bad(
            "nothing to push: say `data`, `line`, `progress`, `state` or `within_s`, or write them to `stdin`",
        )),
        None => Ok(PushResponse::One {
            at_ms: worker.push(&slot, push).await?,
        }),
    }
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
    /// This worker's clock, for the age of what was pushed.
    pub now_ms: i64,
    /// It was written for the Context and isn't there: why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_context: Option<&'static str>,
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
    /// What the person chose of it in the Context.
    pub context: Chosen,
    /// The last of all that was pushed to it, once something was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed: Option<Told>,
}

impl Row {
    pub fn of(widget: Widget, pushed: Option<Told>) -> Self {
        Self {
            context: widget.context,
            pushed,
            places: widget.told_places(),
            version: widget.version(),
            written_ms: widget.now().written_ms,
            kept: widget.dashboard.is_some(),
            widget_id: widget.id,
            session_id: widget.session_id,
            title: widget.title,
            text: widget.text,
            calls: widget.calls,
            observes: widget.observes,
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
    let (source, pushed) = worker
        .shelf(move |shelf| {
            let source = shelf.source(&id, Some(version))?;
            Ok((source, shelf.slot(&id)?.pushed()))
        })
        .await?;
    Ok(ReadResponse {
        out_of_context: widget.out_of_context(),
        widget: Row::of(widget, pushed.map(|pushed| pushed.whole())),
        of_version: version,
        source,
        now_ms: now_ms(),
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
    pub widgets: Listed,
    /// This worker's clock, for the age of what was pushed.
    pub now_ms: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Listed {
    Conversation(Vec<Row>),
    /// For the iii app alone, which says no conversation: all that there are. It
    /// forgets what it kept for one that isn't among them.
    All(Vec<There>),
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct There {
    pub widget_id: String,
    pub session_id: String,
}

async fn list(worker: Arc<Worker>, caller: Caller, _: ListRequest) -> Res<ListResponse> {
    if caller.session.is_none() && (caller.agent || !worker.an_app_asks().await) {
        return Err(bad("this call doesn't say its conversation"));
    }
    let widgets = worker.shelf(move |shelf| {
        let widgets = shelf.list(caller.session.as_deref()).into_iter();
        if caller.session.is_none() {
            let there = widgets.map(|widget| There {
                widget_id: widget.id,
                session_id: widget.session_id,
            });
            return Ok(Listed::All(there.collect()));
        }
        let rows = widgets.map(|widget| {
            let pushed = shelf.pushes.of(&widget.id).and_then(|slot| slot.pushed());
            Row::of(widget, pushed.map(|pushed| pushed.told()))
        });
        Ok(Listed::Conversation(rows.collect()))
    });
    Ok(ListResponse {
        widgets: widgets.await?,
        now_ms: now_ms(),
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
