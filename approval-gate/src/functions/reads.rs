//! Calls that only read, which need no person when nothing decided them: the
//! last step of `approval::gate`, for a call no rule, grant, floor or policy
//! covers.
//!
//! - What the machine has to offer and where iii cloud stands ([`OPEN`]), in
//!   any conversation. `iii-cloud::status` with `refresh` reads GitHub and iii
//!   cloud again and keeps the answer; it changes nothing in either.
//!   `iii-cloud::check::read` may return a file that a check left (`left`),
//!   and `iii-cloud::version::file` returns one of the repository (`path`):
//!   one with a closed name asks.
//! - The person's work on this machine and what was said in it ([`THEIRS`]),
//!   only in a conversation the person opened: the agent there reads what they
//!   read. The control plane says which conversation that is, and what its agent
//!   reads. `session::*`, which knows nothing of that, asks.
//! - `fp`'s transforms ([`TRANSFORMS`]): each computes its answer from its
//!   arguments, calls nothing and keeps nothing.
//! - The files of the conversation's own project ([`project_read`]). A search
//!   there runs with `open_files_only`, so that `coder::search` looks into the
//!   same files that a read would open; with an `ide` worker that does not know
//!   the field, it asks.
//! - An `fp::batch` or `fp::pipe` in which every step would pass alone, by this
//!   module or by what the ladder says of it.

use std::time::Duration;

use iii_open_files::path_is_open;
use iii_sdk::CallRequest;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::Deps;
use crate::config::WorkerConfig;
use crate::ladder::{self, Asker, CallView, HoldCause, Outcome};
use crate::policy::{CONTRACT_LOOKUP_BUDGET_MS, PolicyClient};
use crate::project_read;
use crate::types::ApprovalSettings;

const OPEN: [&str; 14] = [
    "engine::functions::info",
    "engine::functions::list",
    "directory::skills::index",
    "directory::skills::list",
    "directory::skills::get",
    "directory::search_functions",
    "coder::info",
    "iii-cloud::status",
    "iii-cloud::machine::status",
    "iii-cloud::alerts",
    "iii-cloud::check::get",
    "iii-cloud::logs::said",
    "iii-cloud::logs::lines",
    "iii-cloud::version::changes",
];
/// The person's own work, for the agent of a conversation they opened.
const THEIRS: [&str; 9] = [
    "control-plane::summary::get",
    "control-plane::attention::list",
    "control-plane::attention::get",
    "control-plane::activities::list",
    "control-plane::activities::get",
    "control-plane::activities::graph",
    "control-plane::activities::explain",
    "control-plane::activities::result",
    "control-plane::activities::transcript",
];
const WHOSE: &str = "control-plane::authority::of";
/// How long the gate waits to hear whose conversation it is.
const WHOSE_BUDGET: Duration = Duration::from_millis(1_500);
const CHECK_READ: &str = "iii-cloud::check::read";
const VERSION_FILE: &str = "iii-cloud::version::file";

/// Every transform of the `fp` worker; a test of `fp` keeps the two the same.
pub const TRANSFORMS: [&str; 27] = [
    "fp::get",
    "fp::pick",
    "fp::omit",
    "fp::take",
    "fp::drop",
    "fp::map",
    "fp::filter",
    "fp::split",
    "fp::join",
    "fp::uniq",
    "fp::uniqBy",
    "fp::differenceBy",
    "fp::coverage",
    "fp::size",
    "fp::compact",
    "fp::nth",
    "fp::getOr",
    "fp::flatten",
    "fp::sortBy",
    "fp::reverse",
    "fp::sum",
    "fp::mean",
    "fp::min",
    "fp::max",
    "fp::groupBy",
    "fp::countBy",
    "fp::when",
];

/// How a call that needs no person runs.
pub enum Runs {
    AsSent,
    With(Value),
}

/// How `call`, which nothing decided, runs without a person; `None`: it asks.
pub async fn pass(
    deps: &Deps,
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
) -> Option<Runs> {
    // Another namespace is another machine. A `rules` list that is not valid
    // as a whole might have decided the call.
    if call.namespace != call.implicit_namespace || cfg.rules_if_valid().is_none() {
        return None;
    }
    let place = Place {
        deps,
        session_id: call.session_id,
        in_a_project: OnceCell::new(),
        opened_by_person: OnceCell::new(),
        search_keeps_out: OnceCell::new(),
    };
    match call.function_id {
        "fp::batch" => steps(&place, cfg, settings, call, "calls").await,
        "fp::pipe" => steps(&place, cfg, settings, call, "through").await,
        _ => place.read(call).await,
    }
}

/// What the calls of one hook ask about the conversation, read once.
struct Place<'a> {
    deps: &'a Deps,
    session_id: &'a str,
    in_a_project: OnceCell<bool>,
    opened_by_person: OnceCell<bool>,
    search_keeps_out: OnceCell<bool>,
}

impl Place<'_> {
    async fn read(&self, call: &CallView<'_>) -> Option<Runs> {
        if OPEN.contains(&call.function_id) || TRANSFORMS.contains(&call.function_id) {
            return Some(Runs::AsSent);
        }
        if THEIRS.contains(&call.function_id) {
            let theirs = self
                .opened_by_person
                .get_or_init(|| opened_by_person(self.deps, self.session_id));
            return theirs.await.then_some(Runs::AsSent);
        }
        let open = |path: &Value| path.as_str().is_some_and(|path| path_is_open("", path));
        match call.function_id {
            CHECK_READ => {
                let left = &call.arguments["left"];
                return (left.is_null() || open(left)).then_some(Runs::AsSent);
            }
            VERSION_FILE => return open(&call.arguments["path"]).then_some(Runs::AsSent),
            _ => {}
        }
        if !project_read::is_open(call)
            || !*self
                .in_a_project
                .get_or_init(|| super::gate::in_a_project(self.deps, self.session_id))
                .await
        {
            return None;
        }
        if call.function_id != project_read::SEARCH {
            return Some(Runs::AsSent);
        }
        let keeps_out = self
            .search_keeps_out
            .get_or_init(|| search_keeps_out(self.deps, call.namespace))
            .await;
        keeps_out.then(|| {
            let mut arguments = call.arguments.clone();
            arguments[project_read::OPEN_FILES_ONLY] = json!(true);
            Runs::With(arguments)
        })
    }
}

/// Whether the person opened this conversation, as the control plane tells it.
/// No such worker, an error or no answer in time is a no: the call asks.
async fn opened_by_person(deps: &Deps, session_id: &str) -> bool {
    let request = CallRequest {
        function_id: WHOSE.into(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(WHOSE_BUDGET.as_millis() as u64),
    };
    let answer = tokio::time::timeout(WHOSE_BUDGET, deps.iii.call(request)).await;
    matches!(answer, Ok(Ok(says)) if says["opened_by_person"] == json!(true))
}

/// Whether the `coder::search` that will run can leave the closed files out.
async fn search_keeps_out(deps: &Deps, namespace: Option<&str>) -> bool {
    let contract =
        deps.iii
            .request_format(project_read::SEARCH, namespace, CONTRACT_LOOKUP_BUDGET_MS);
    contract
        .await
        .ok()
        .flatten()
        .is_some_and(|format| format["properties"][project_read::OPEN_FILES_ONLY].is_object())
}

/// A batch or a pipe passes when each of its steps would. `fp` calls a step
/// with the filesystem scope of the whole, in this namespace unless the step
/// names another.
async fn steps(
    place: &Place<'_>,
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    list: &str,
) -> Option<Runs> {
    let mut whole = call.arguments.clone();
    let scope = whole["fs_scope"].clone();
    let steps = whole.get_mut(list)?.as_array_mut()?;
    if steps.is_empty() {
        return None;
    }
    for (at, step) in steps.iter_mut().enumerate() {
        let function_id = step["function"].as_str()?.to_owned();
        let namespace = match &step["namespace"] {
            Value::Null => call.implicit_namespace,
            named => Some(named.as_str()?),
        };
        let mut arguments = match &step["payload"] {
            Value::Null => json!({}),
            payload => payload.clone(),
        };
        arguments
            .as_object_mut()?
            .insert("fs_scope".into(), scope.clone());
        // What the step before answers is not known yet: nothing that is
        // judged here may be where it lands.
        if list == "through"
            && at > 0
            && (!project_read::is_free(threaded_into(step)?)
                || cfg.permissions().turns_on_arguments(
                    namespace,
                    call.implicit_namespace,
                    &function_id,
                    settings.mode,
                ))
        {
            return None;
        }
        let view = CallView {
            session_id: call.session_id,
            function_id: &function_id,
            namespace,
            implicit_namespace: call.implicit_namespace,
            arguments: &arguments,
            limited: call.limited,
        };
        match ladder::decide(cfg, settings, &view, place.deps.iii.as_ref(), Asker::Gate).await {
            Outcome::Allow => {}
            Outcome::Hold(HoldCause::NoRule) if namespace == call.implicit_namespace => {
                if let Runs::With(mut arguments) = place.read(&view).await? {
                    arguments.as_object_mut()?.remove("fs_scope");
                    step["payload"] = arguments;
                }
            }
            _ => return None,
        }
    }
    Some(Runs::With(whole))
}

/// The argument of a pipe's step that the answer of the step before replaces.
fn threaded_into(step: &Value) -> Option<&str> {
    let pointer = match &step["into"] {
        Value::Null => "/value",
        into => into.as_str()?,
    };
    let argument = pointer.strip_prefix('/')?.split('/').next()?;
    // An escaped name is spelled otherwise than the argument it lands on.
    (!argument.is_empty() && !argument.contains('~')).then_some(argument)
}
