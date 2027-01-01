//! Keeps what some functions take and return, and their error texts, off a
//! worker's traces. Their spans, times and outcomes stay.
//!
//! iii-sdk records both on every handler's span, with one switch for the whole
//! process (`III_DISABLE_TRACE_PAYLOADS`). It takes its tracer from the global
//! provider at each call, so a provider in front of the SDK's drops them for
//! the listed functions only.
//!
//! [`Quiet`] is for who gets the error: one about an input that is no object
//! does not repeat it.
//!
//! shortcut: a list of ids beside the registrations. From iii-sdk 0.28.2 on,
//! `RegisterFunction::trace_payloads(false)` can do it for the payloads; the
//! error texts still need this.

use std::borrow::Cow;
use std::time::SystemTime;

use iii_helpers::observability::opentelemetry::global::{self, BoxedSpan, BoxedTracer};
use iii_helpers::observability::opentelemetry::trace::{
    Span, SpanBuilder, SpanContext, Status, Tracer, TracerProvider,
};
use iii_helpers::observability::opentelemetry::{Context, InstrumentationScope, KeyValue};
use schemars::{JsonSchema, r#gen::SchemaGenerator, schema::Schema};
use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error as _};
use serde_json::Value;

/// The events iii-sdk puts a payload or an error text in.
const PAYLOAD_EVENTS: [&str; 3] = ["iii.invocation.input", "iii.invocation.output", "exception"];

/// Puts the filter for `function_ids` in front of the SDK's tracer provider.
/// Call it once the first engine call has answered, before the functions are
/// registered: the SDK sets its provider before it connects, and would replace
/// an earlier one.
pub fn install(function_ids: &'static [&'static str]) {
    global::set_tracer_provider(QuietProvider {
        provider: global::tracer_provider(),
        function_ids,
    });
}

struct QuietProvider {
    provider: global::GlobalTracerProvider,
    function_ids: &'static [&'static str],
}

impl TracerProvider for QuietProvider {
    type Tracer = QuietTracer;

    fn tracer_with_scope(&self, scope: InstrumentationScope) -> QuietTracer {
        QuietTracer {
            tracer: self.provider.tracer_with_scope(scope),
            function_ids: self.function_ids,
        }
    }
}

struct QuietTracer {
    tracer: BoxedTracer,
    function_ids: &'static [&'static str],
}

impl Tracer for QuietTracer {
    type Span = QuietSpan;

    fn build_with_context(&self, builder: SpanBuilder, parent_cx: &Context) -> QuietSpan {
        QuietSpan {
            // iii-sdk names a handler's span `execute <function>`.
            quiet: builder
                .name
                .strip_prefix("execute ")
                .is_some_and(|id| self.function_ids.contains(&id)),
            span: self.tracer.build_with_context(builder, parent_cx),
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

/// A function's input, whose error does not repeat one that is no object: serde
/// quotes it whole (`invalid type: string "typed", expected struct Write`). The
/// function's schema is `T`'s.
pub struct Quiet<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Quiet<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let input = Value::deserialize(deserializer)?;
        let object = input.is_object();
        serde_json::from_value(input)
            .map(Quiet)
            .map_err(|error| match object {
                true => D::Error::custom(error),
                false => D::Error::custom("the input must be an object"),
            })
    }
}

impl<T: JsonSchema> JsonSchema for Quiet<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};

    #[test]
    fn an_input_that_is_no_object_is_not_repeated() {
        #[derive(Debug, serde::Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct Write {
            data: String,
        }
        let told = |input: Value| match serde_json::from_value::<Quiet<Write>>(input) {
            Ok(Quiet(write)) => write.data,
            Err(error) => error.to_string(),
        };
        for input in ["made-up-Passw0rd".into(), 74_317_431.into(), Value::Null] {
            assert_eq!(told(input), "the input must be an object");
        }
        assert_eq!(told(serde_json::json!({})), "missing field `data`");
        assert_eq!(told(serde_json::json!({ "data": "a" })), "a");
        assert_eq!(
            schemars::schema_for!(Quiet<Write>),
            schemars::schema_for!(Write)
        );
    }

    /// The only test of the filter: the tracer provider is the whole process's.
    #[test]
    fn a_listed_function_leaves_no_payload_and_no_error_text() {
        const TYPED: &str = "made-up-Passw0rd";
        let exporter = InMemorySpanExporter::default();
        global::set_tracer_provider(
            SdkTracerProvider::builder()
                .with_simple_exporter(exporter.clone())
                .build(),
        );
        install(&["demo::write"]);

        let kept = |span_name: &'static str| {
            exporter.reset();
            // As iii-sdk records a call that fails.
            let mut span = global::tracer("iii-rust-sdk").start(span_name);
            for event in PAYLOAD_EVENTS {
                span.add_event(event, vec![KeyValue::new("text", TYPED)]);
            }
            span.add_event("retried", vec![]);
            span.set_status(Status::error(TYPED));
            span.end();
            exporter.get_finished_spans().unwrap().remove(0)
        };

        let quiet = kept("execute demo::write");
        assert!(!format!("{quiet:?}").contains(TYPED), "{quiet:?}");
        assert!(matches!(quiet.status, Status::Error { .. }), "{quiet:?}");
        assert_eq!(quiet.events.len(), 1, "{quiet:?}");
        // One whose id only starts the same, and a span of another kind.
        for name in ["execute demo::write-all", "demo::write"] {
            let whole = kept(name);
            assert_eq!(whole.events.len(), 4, "{whole:?}");
            assert_eq!(whole.status, Status::error(TYPED));
        }
    }
}
