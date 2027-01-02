//! What the harness's traces do not hold: the input and the output of the
//! functions around a chat's key (`harness::chat-key::*`), of the steps of a
//! sign-in (`harness::accounts::sign_in::*`), which carry its link and its code,
//! and of those a worker's answer comes to before the private values are cut
//! out of it.
//!
//! iii-sdk records both on every handler's span, with one switch for the
//! whole process (`III_DISABLE_TRACE_PAYLOADS`). It takes its tracer from the
//! global provider at each call, so a provider in front of the SDK's drops
//! them for these functions only. Their spans, times and outcomes stay.

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;
use std::time::SystemTime;

use iii_helpers::observability::opentelemetry::global::{self, BoxedSpan, BoxedTracer};
use iii_helpers::observability::opentelemetry::trace::{
    Span, SpanBuilder, SpanContext, Status, Tracer, TracerProvider,
};
use iii_helpers::observability::opentelemetry::{Context, InstrumentationScope, KeyValue};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::deps::Deps;
use crate::error::HarnessError;

/// The handler spans (iii-sdk names them `execute <function>`) that keep
/// neither payloads nor error texts: a request that does not parse is quoted
/// in its error.
const QUIET_SPANS: [&str; 8] = [
    "execute iii::background::running",
    "execute harness::chat-key::",
    // An event as its source told it, before it is known whose it is.
    "execute harness::outside::on-event",
    "execute harness::accounts::sign_in::",
    // What a worker answered, reported or printed, before it is cut.
    "execute harness::observer::deliver",
    "execute harness::function::resolve",
    "execute harness::turn::report",
    "execute harness::background::",
];

/// The same, only while `secrets` keeps a private value: what comes here is
/// most often a person's or the model's, and worth having in a trace.
const QUIET_WHILE_KEPT: [&str; 4] = [
    "execute harness::send",
    "execute harness::ask::open",
    // An agent of another harness reads workers' answers with nothing cut.
    "execute harness::tell",
    "execute harness::peers",
];

/// The events iii-sdk puts a payload or an error text in.
const PAYLOAD_EVENTS: [&str; 3] = ["iii.invocation.input", "iii.invocation.output", "exception"];

/// Put the filter in front of the SDK's tracer provider. Call it once the
/// first engine call has answered: the SDK sets its provider before it
/// connects, and would replace an earlier one.
pub fn install() {
    global::set_tracer_provider(QuietProvider(global::tracer_provider()));
}

/// Registers a function whose payloads stay out of traces and observers.
pub(crate) fn register<Req, Resp, F, Fut>(
    iii: &IIIClient,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, HarnessError>> + Send + 'static,
{
    debug_assert!(is_quiet(&format!("execute {id}")), "{id} is traced whole");
    let deps = deps.clone();
    let registration = RegisterFunction::new_async(move |req: Req| {
        let (deps, handler) = (deps.clone(), handler.clone());
        async move { handler(deps, req).await.map_err(Error::from) }
    });
    iii.register_function(
        id,
        registration
            .description(description)
            .metadata(if id == crate::background::RUNNING_ID {
                serde_json::json!({"internal":true,"trace_hidden":true})
            } else {
                serde_json::json!({"internal":true})
            })
            .observable(false),
    );
}

fn is_quiet(span: &str) -> bool {
    QUIET_SPANS.iter().any(|prefix| span.starts_with(prefix))
        || (QUIET_WHILE_KEPT.contains(&span) && crate::private_form::may_be_kept())
}

struct QuietProvider(global::GlobalTracerProvider);

impl TracerProvider for QuietProvider {
    type Tracer = QuietTracer;

    fn tracer_with_scope(&self, scope: InstrumentationScope) -> QuietTracer {
        QuietTracer(self.0.tracer_with_scope(scope))
    }
}

struct QuietTracer(BoxedTracer);

impl Tracer for QuietTracer {
    type Span = QuietSpan;

    fn build_with_context(&self, builder: SpanBuilder, parent_cx: &Context) -> QuietSpan {
        QuietSpan {
            quiet: is_quiet(&builder.name),
            span: self.0.build_with_context(builder, parent_cx),
        }
    }
}

struct QuietSpan {
    span: BoxedSpan,
    quiet: bool,
}

impl Span for QuietSpan {
    fn add_event_with_timestamp<T>(
        &mut self,
        name: T,
        timestamp: SystemTime,
        attributes: Vec<KeyValue>,
    ) where
        T: Into<Cow<'static, str>>,
    {
        let name = name.into();
        if !(self.quiet && PAYLOAD_EVENTS.contains(&name.as_ref())) {
            self.span
                .add_event_with_timestamp(name, timestamp, attributes);
        }
    }

    fn span_context(&self) -> &SpanContext {
        self.span.span_context()
    }

    fn is_recording(&self) -> bool {
        self.span.is_recording()
    }

    fn set_attribute(&mut self, attribute: KeyValue) {
        self.span.set_attribute(attribute);
    }

    fn set_status(&mut self, status: Status) {
        self.span.set_status(match status {
            Status::Error { .. } if self.quiet => Status::error(""),
            status => status,
        });
    }

    fn update_name<T>(&mut self, new_name: T)
    where
        T: Into<Cow<'static, str>>,
    {
        self.span.update_name(new_name);
    }

    fn add_link(&mut self, span_context: SpanContext, attributes: Vec<KeyValue>) {
        self.span.add_link(span_context, attributes);
    }

    fn end_with_timestamp(&mut self, timestamp: SystemTime) {
        self.span.end_with_timestamp(timestamp);
    }
}

#[cfg(test)]
mod tests {
    use super::{QUIET_WHILE_KEPT, is_quiet};

    #[test]
    fn what_brings_a_workers_answer_is_not_traced() {
        for id in [
            crate::functions::observer_deliver::DELIVER_ID,
            crate::functions::FUNCTION_RESOLVE_ID,
            crate::functions::ext_turn::REPORT_ID,
            crate::background::ON_JOB_CHANGED_ID,
        ] {
            assert!(is_quiet(&format!("execute {id}")), "{id}");
        }
        assert!(!is_quiet("execute harness::status"));
    }

    // Prevents: the words of a chat that writes to another, whole in a trace
    // while what the other chat gets is cut.
    #[test]
    fn what_an_agent_tells_another_chat_is_not_traced_while_a_value_is_kept() {
        for id in [crate::tell::TELL_ID, crate::tell::peers::PEERS_ID] {
            let span = format!("execute {id}");
            assert!(QUIET_WHILE_KEPT.contains(&span.as_str()), "{id}");
        }
    }
}
