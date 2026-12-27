//! Who made a call: an agent, or somebody else. The harness names the
//! conversation a call is made for, on the call or in the baggage of the
//! turn. A call that names none is taken for a person's, whoever makes it.

/// Where a call the harness makes for a session by itself names it, as for an
/// agent's observer (`harness/src/clients/engine.rs`).
const SESSION_STAMP: &str = "__harness_session";
/// The baggage of an agent's turn that names its conversation.
const SESSION_BAGGAGE: &str = "iii.session.id";
/// Where every observer an agent sets up delivers
/// (`harness/src/functions/observer_deliver.rs`).
pub const AGENTS_TARGET: &str = "harness::observer::deliver";

/// Whether the running call is made for a conversation. Read it in the
/// handler's own task: a spawned one without the context sees nothing.
pub fn is_agent() -> bool {
    use opentelemetry::baggage::BaggageExt;
    let named = |id: &str| !id.trim().is_empty();
    opentelemetry::Context::current()
        .baggage()
        .get(SESSION_BAGGAGE)
        .is_some_and(|id| named(id.as_ref()))
        || iii_sdk::current_invocation()
            .and_then(|call| {
                let stamp = call.metadata?;
                Some(named(stamp.get(SESSION_STAMP)?.as_str()?))
            })
            .unwrap_or(false)
}

/// Runs `call` as one an agent's turn makes. On the test's own thread: the
/// context is this thread's.
#[cfg(test)]
pub(crate) async fn as_agent<F: std::future::Future>(call: F) -> F::Output {
    use opentelemetry::baggage::BaggageExt;
    let context = opentelemetry::Context::current_with_baggage(vec![opentelemetry::KeyValue::new(
        SESSION_BAGGAGE,
        "s-1",
    )]);
    let _guard = context.attach();
    call.await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_call_of_a_conversation_is_an_agents() {
        assert!(!is_agent());
        assert!(as_agent(async { is_agent() }).await);
    }

    /// The harness may rename them: whoever it calls for has to be known.
    #[test]
    fn the_names_are_the_harness_own() {
        for (file, line) in [
            (
                "clients/engine.rs",
                format!("pub const SESSION_STAMP: &str = \"{SESSION_STAMP}\";"),
            ),
            (
                "functions/observer_deliver.rs",
                format!("pub const DELIVER_ID: &str = \"{AGENTS_TARGET}\";"),
            ),
        ] {
            let source = format!("{}/../harness/src/{file}", env!("CARGO_MANIFEST_DIR"));
            let harness = std::fs::read_to_string(&source).expect("the harness beside this worker");
            assert!(harness.contains(&line), "no `{line}` in {source}");
        }
    }
}
