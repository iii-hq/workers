//! `browser::steps::read`, and which step of the agent an act is.

use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::accessibility::{
    AxNode, GetPartialAxTreeParams, QueryAxTreeParams,
};
use chromiumoxide::cdp::browser_protocol::dom::{BackendNodeId, ResolveNodeParams};
use chromiumoxide::cdp::js_protocol::runtime::{
    CallArgument, CallFunctionOnParams, EvaluateParams,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::timeout;

use super::act::{self, ActInput};
use super::{elements, node_of_object, object_group, ref_backend_id, release_group};
use crate::session::{Session, node_at, patient, steps::Act};
use crate::snapshot;
use crate::steps::{Doing, Element, Step};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StepsReadInput {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StepsReadOutput {
    /// The last 50, the newest first.
    pub steps: Vec<Step>,
}

/// How long an act waits to know where it is, when the page is busy.
const WHERE: Duration = Duration::from_millis(250);
/// How long its answer waits for the name, once the act is done. A name takes a few
/// milliseconds; the first in a large page, or one while the page is busy, a tenth
/// of a second.
const NAME: Duration = Duration::from_millis(150);
/// The same where the answer waits for the page to settle: as long as for that.
const NAME_AS_IT_SETTLES: Duration = Duration::from_millis(400);

/// Most that is asked for to know what a name is made of: an element has one label
/// or two.
const PARTS: usize = 5;

/// The element that has the focus, in whatever document or shadow root.
const FOCUSED: &str = "(() => { let e = document.activeElement; \
    for (let i = 0; i < 20; i++) { let inner; \
        try { inner = e?.shadowRoot?.activeElement ?? e?.contentDocument?.activeElement } catch {} \
        if (!inner) break; e = inner } \
    return e })()";

/// An act, by what is known before it is done.
pub(super) fn doing(session: &Session, act: &ActInput) -> Option<Doing> {
    let on = || {
        let known = act.r#ref.as_deref().and_then(|r| session.element(r));
        known.unwrap_or_else(Element::unknown)
    };
    Some(match act.action.as_str() {
        "click" => Doing::Click(on()),
        "hover" => Doing::Hover(on()),
        "type" => Doing::Write(on()),
        "select" => Doing::Choose(on()),
        "press" => match act.key.as_deref().and_then(act::key_spec) {
            Some(spec) => Doing::Key(spec.key),
            // A letter would be writing.
            None => Doing::Write(Element::unknown()),
        },
        "scroll" => Doing::Scroll,
        "drag" => Doing::Drag,
        _ => return None,
    })
}

/// What an act is on that nobody has named yet.
pub(super) enum Pointed {
    Node(BackendNodeId),
    Ref(String),
}

/// Read before the act, which may change what is there. None: it has its name,
/// or nobody can say it.
pub(super) async fn pointed_at(session: &Session, act: &ActInput) -> Option<Pointed> {
    if session.engine().is_spawned_server() {
        return None;
    }
    let node = match (act.action.as_str(), &act.r#ref, act.x, act.y) {
        ("click" | "hover" | "type" | "select", Some(r), ..) => {
            let is_known = session.element(r).is_some();
            return (!is_known).then(|| Pointed::Ref(r.clone()));
        }
        ("click" | "hover", None, Some(x), Some(y)) => {
            let node = async { node_at(&session.page, x, y).await.ok() };
            timeout(patient(WHERE), node).await
        }
        ("type", None, ..) => timeout(patient(WHERE), focused(session)).await,
        _ => return None,
    };
    node.ok().flatten().map(Pointed::Node)
}

async fn focused(session: &Session) -> Option<BackendNodeId> {
    let group = object_group();
    let node = async {
        let focused = EvaluateParams::builder()
            .expression(FOCUSED)
            .object_group(group.as_str())
            .build()
            .ok()?;
        let focused = session.page.execute(focused).await.ok()?;
        let object = focused.result.result.object_id.clone()?;
        node_of_object(session, object).await.ok()
    }
    .await;
    release_group(session, &group).await;
    node
}

/// Ask Chromium, once the act is done. A name that takes longer is not told.
pub(super) async fn name(session: &Session, pointed: Pointed, act: &Act, settles: bool) {
    let limit = if settles { NAME_AS_IT_SETTLES } else { NAME };
    let named = async {
        let node = match pointed {
            Pointed::Node(node) => node,
            Pointed::Ref(r) => BackendNodeId::new(ref_backend_id(session, &r).await.ok()?),
        };
        name_node(session, node).await
    };
    if let Ok(Some(element)) = timeout(patient(limit), named).await {
        act.is_on(element);
    }
}

pub(super) async fn name_node(session: &Session, node: BackendNodeId) -> Option<Element> {
    let tree = GetPartialAxTreeParams::builder()
        .backend_node_id(node)
        .fetch_relatives(true);
    let nodes = session.page.execute(tree.build()).await.ok()?.result.nodes;
    let element = snapshot::acted_on_first(&nodes, &[])?;
    if !element.has_a_name() {
        return Some(element);
    }
    let Some(named) = snapshot::named_first(&nodes) else {
        return Some(element.unnamed());
    };
    // The tree tells of closed shadow roots, the page of all that the tree leaves
    // out. What somebody wrote may be in the name also when nobody can tell.
    let besides = async {
        if named.left_out.len() > PARTS {
            return None;
        }
        let besides = all_in(session, named.left_out).await?;
        snapshot::acted_on_first(&nodes, &besides)
    };
    let written = is_written(session, named.on, named.is_field);
    let (besides, written) = tokio::join!(besides, written);
    let is_clear = written == Some(false);
    Some(besides.filter(|_| is_clear).unwrap_or(element.unnamed()))
}

/// Whether the page finds what somebody wrote in what the name of this is made of.
async fn is_written(session: &Session, on: BackendNodeId, is_field: bool) -> Option<bool> {
    let group = object_group();
    let written = async {
        let on = ResolveNodeParams::builder()
            .backend_node_id(on)
            .object_group(group.as_str());
        let on = session.page.execute(on.build()).await.ok()?;
        let written = CallFunctionOnParams::builder()
            .function_declaration(elements::is_written_fn())
            .object_id(on.result.object.object_id.clone()?)
            .argument(CallArgument::builder().value(is_field).build())
            .return_by_value(true)
            .build()
            .ok()?;
        let written = session.page.execute(written).await.ok()?;
        written.result.result.value.as_ref()?.as_bool()
    }
    .await;
    release_group(session, &group).await;
    written
}

/// The accessibility tree of each of these.
async fn all_in(session: &Session, parts: Vec<BackendNodeId>) -> Option<Vec<AxNode>> {
    let mut all = Vec::new();
    for part in parts {
        let part = QueryAxTreeParams::builder().backend_node_id(part);
        let part = session.page.execute(part.build()).await.ok()?;
        all.extend(part.result.nodes);
    }
    Some(all)
}
