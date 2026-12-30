//! What a quiet function's span keeps, with the events iii-sdk writes. In a
//! process of its own: the tracer provider is global. `harness` tests the
//! same filter behind the real SDK (`tests/quiet_traces.rs`).
use iii_helpers::observability::opentelemetry::trace::{Span, Status, Tracer, TracerProvider};
use iii_helpers::observability::opentelemetry::{KeyValue, global};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SimpleSpanProcessor};

const VALUE: &str = "qy_live_canary_4d1f";

#[test]
fn a_quiet_function_leaves_neither_payload_nor_error_text() {
    let exporter = InMemorySpanExporter::default();
    global::set_tracer_provider(
        SdkTracerProvider::builder()
            .with_span_processor(SimpleSpanProcessor::new(exporter.clone()))
            .build(),
    );
    iii_private_values::quiet_traces(&["payments::check"]);
    let tracer = global::tracer_provider().tracer("iii-sdk");
    for name in ["execute payments::check", "execute payments::list"] {
        let mut span = tracer.start(name);
        for event in [
            "iii.invocation.input",
            "iii.invocation.output",
            "exception",
            "note",
        ] {
            span.add_event(event, vec![KeyValue::new("text", VALUE)]);
        }
        span.set_status(Status::error(VALUE));
        span.end();
    }
    let spans = exporter.get_finished_spans().unwrap();
    let [quiet, whole] = &spans[..] else {
        panic!("two spans: {spans:?}")
    };
    let events: Vec<&str> = quiet.events.iter().map(|event| &*event.name).collect();
    assert_eq!(events, ["note"]);
    // It still says that the call failed.
    assert_eq!(quiet.status, Status::error(""));
    assert_eq!(whole.events.len(), 4);
    assert_eq!(whole.status, Status::error(VALUE));
}
