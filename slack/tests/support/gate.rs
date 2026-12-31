//! A describer, called as the approval gate calls it: only its lines count.

use iii_sdk::{Caller, InvocationCtx, scope};
use slack::deps::Deps;
use slack::said::{self, Description, Held, Request};

/// What the engine says of a call that `worker` makes.
pub fn from(worker: Option<&str>) -> InvocationCtx {
    InvocationCtx {
        function_id: "a::describe".into(),
        invocation_id: "i-1".into(),
        caller: Some(Caller {
            worker_name: worker.map(str::to_string),
            ..Caller::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

pub async fn describe<R: Request>(deps: &Deps, id: &'static str, held: Held) -> Description {
    describe_for::<R>(Some(said::GATE), deps, id, held).await
}

pub async fn describe_for<R: Request>(
    worker: Option<&str>,
    deps: &Deps,
    id: &'static str,
    held: Held,
) -> Description {
    scope(from(worker), said::describe::<R>(deps, id, held)).await
}
