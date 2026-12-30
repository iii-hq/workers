//! iii-sdk records the input and the output of every handler on its span,
//! and the text of every error (as an `exception` event and as the span's
//! status). `III_DISABLE_TRACE_PAYLOADS=1` turns the first two off for the
//! whole process and never the third; `observable(false)` turns off neither.
//! The SDK takes its tracer from the global provider at each call, so a
//! provider in front of the SDK's drops all three for the functions named
//! here only. Their spans, times and outcomes stay.
use std::borrow::Cow;
use std::sync::Arc;
use std::time::SystemTime;

use iii_helpers::observability::opentelemetry::global::{self, BoxedSpan, BoxedTracer};
use iii_helpers::observability::opentelemetry::trace::{
    Span, SpanBuilder, SpanContext, Status, Tracer, TracerProvider,
};
use iii_helpers::observability::opentelemetry::{Context, InstrumentationScope, KeyValue};

/// The events iii-sdk puts a payload or an error text in.
const PAYLOAD_EVENTS: [&str; 3] = ["iii.invocation.input", "iii.invocation.output", "exception"];

/// Keep the payloads and the error texts of these functions out of this
/// process's traces. A name that ends in `::` stands for every function
/// under it. Call it once, after the first engine call has answered: the SDK
/// sets its provider before it connects, and would replace an earlier one.
pub fn quiet_traces(functions: &[&str]) {
    global::set_tracer_provider(QuietProvider {
        inner: global::tracer_provider(),
        functions: functions.iter().map(|&id| id.to_owned()).collect(),
    });
}

/// Whether `span` is the handler of one of `functions`: iii-sdk names it
/// `execute <function>`.
fn is_quiet(functions: &[String], span: &str) -> bool {
    span.strip_prefix("execute ").is_some_and(|id| {
        functions
            .iter()
            .any(|quiet| id == quiet || (quiet.ends_with("::") && id.starts_with(quiet.as_str())))
    })
}

struct QuietProvider {
    inner: global::GlobalTracerProvider,
    functions: Arc<[String]>,
}

impl TracerProvider for QuietProvider {
    type Tracer = QuietTracer;

    fn tracer_with_scope(&self, scope: InstrumentationScope) -> QuietTracer {
        QuietTracer {
            inner: self.inner.tracer_with_scope(scope),
            functions: self.functions.clone(),
        }
    }
}

struct QuietTracer {
    inner: BoxedTracer,
    functions: Arc<[String]>,
}

impl Tracer for QuietTracer {
    type Span = QuietSpan;

    fn build_with_context(&self, builder: SpanBuilder, parent_cx: &Context) -> QuietSpan {
        QuietSpan {
            quiet: is_quiet(&self.functions, &builder.name),
            span: self.inner.build_with_context(builder, parent_cx),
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
    use super::*;

    #[test]
    fn only_the_functions_named_are_quiet() {
        let functions = [
            "payments::check".to_owned(),
            "payments::private::".to_owned(),
        ];
        for (span, quiet) in [
            ("execute payments::check", true),
            ("execute payments::check-other", false),
            ("execute payments::private::read", true),
            ("execute payments::list", false),
            ("payments::check", false),
        ] {
            assert_eq!(is_quiet(&functions, span), quiet, "{span}");
        }
    }
}
