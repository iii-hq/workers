//! The worker's functions.
//!
//! | Function | Request | Response |
//! |---|---|---|
//! | `system::snapshot` | `{}` | everything now, and what does not change |
//! | `system::history` | `{series, window}` | `{window, step_s, end_at, series}` |
//! | `system::on-sample` | observable, private | each sample: `{at, values}` |
//! | `system::volumes` | `{}` | `{options: [{value, label, detail}]}` |
//!
//! `system::native-ui` (the System page) is registered by
//! [`crate::native_ui`].

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Call, IIIClient, Match, Observer, RegisterFunction};
use serde_json::Value;

use crate::model::{Empty, HistoryRequest, HistoryResponse, SampleEvent, Snapshot, VolumeOptions};
use crate::sampler::{ON_SAMPLE_FN, Shared};

pub const SNAPSHOT_FN: &str = "system::snapshot";
pub const HISTORY_FN: &str = "system::history";
pub const VOLUMES_FN: &str = "system::volumes";

pub const SNAPSHOT_DESCRIPTION: &str = "The machine the engine runs on, now: host (name, OS, kernel, \
     arch, uptime), CPU (model, threads, usage %, MHz, load), memory and swap (bytes), every \
     temperature sensor (°C), GPUs (busy %, VRAM, °C), disks (read/write B/s, busy %), volumes \
     (bytes), physical network interfaces (rx/tx B/s) and the virtual ones by name.";

pub const HISTORY_DESCRIPTION: &str = "History of the machine's series for a window: 1m (a point a \
     second, only while system::on-sample is observed), 15m (10 s), 1h (1 min) or 24h (15 min). \
     Keys: cpu, ram, swap, gpu, vram, space (%), load, temp (°C), disk.read, disk.write, net.rx, \
     net.tx (B/s), and <key>:<device> per device (gpu:card1, space:/, net.rx:enp8s0). Empty \
     series: all. Gaps are null; memory only, a restart starts empty.";

pub const ON_SAMPLE_DESCRIPTION: &str = "One call per sample of the machine: { at, values: { <key>: \
     number } } with the keys of system::history. Observed, the worker samples every second and \
     each new observer gets the current sample at once; unobserved, every 10 seconds. Takes no \
     args. Only the system worker calls it.";

pub const VOLUMES_DESCRIPTION: &str = "The volumes (real filesystems, one per device, / first) as \
     options: { options: [{ value: <mount point>, label, detail: '<fs> · <used> of <size>' }] }.";

/// The observer a call of `system::on-sample` is for: its metadata's
/// `for_observer`. `None` for a sample every observer receives.
fn for_observer(call: &Call) -> Option<&str> {
    call.metadata
        .as_ref()
        .and_then(|metadata| metadata["for_observer"].as_str())
}

/// The match hook: a sample for one observer (its first) goes to it alone,
/// every other sample to every observer.
fn wants(observer_id: &str, call: &Call) -> bool {
    for_observer(call).is_none_or(|id| id == observer_id)
}

fn schema<T: schemars::JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

/// Sets the hooks of `system::on-sample` (count the observers, serve each
/// new one its first sample), then registers the four functions.
pub fn register(iii: &IIIClient, shared: Arc<Shared>) -> Vec<FunctionRef> {
    {
        let shared = shared.clone();
        iii.on_observer_added_for(ON_SAMPLE_FN, move |observer: Observer| {
            let shared = shared.clone();
            async move {
                shared.observer_added(observer.id());
                tracing::debug!(observer = %observer.id(), "system::on-sample observed");
                // Active once this hook returns: wait for that, then wake
                // the loop to sample for it.
                tokio::spawn(async move {
                    match observer.accepted().await {
                        Ok(()) => shared.observer_accepted(observer.id()),
                        Err(error) => {
                            tracing::debug!(observer = %observer.id(), %error, "observer not accepted");
                            shared.observer_removed(observer.id());
                        }
                    }
                });
                Ok(())
            }
        });
    }
    {
        let shared = shared.clone();
        iii.on_observer_removed_for(ON_SAMPLE_FN, move |observer: Observer| {
            let shared = shared.clone();
            async move {
                shared.observer_removed(observer.id());
                tracing::debug!(observer = %observer.id(), "system::on-sample observer removed");
            }
        });
    }
    iii.on_observation_match_for(
        ON_SAMPLE_FN,
        Match::predicate(|observer, call| wants(observer.id(), call)),
    );

    let mut functions = Vec::new();
    // The handler returns the sample it is called with: observers observe
    // it. A `Value` passes by move, uncopied, on the worker's own calls.
    functions.push(
        iii.register_function(
            ON_SAMPLE_FN,
            RegisterFunction::new(|sample: Value| Ok::<Value, Error>(sample))
                .request_format(schema::<SampleEvent>())
                .response_format(schema::<SampleEvent>())
                .description(ON_SAMPLE_DESCRIPTION)
                .private(),
        ),
    );
    {
        let shared = shared.clone();
        functions.push(
            iii.register_function(
                SNAPSHOT_FN,
                RegisterFunction::new(move |_: Empty| Ok::<Snapshot, Error>(shared.snapshot()))
                    .description(SNAPSHOT_DESCRIPTION),
            ),
        );
    }
    {
        let shared = shared.clone();
        functions.push(
            iii.register_function(
                HISTORY_FN,
                RegisterFunction::new(move |request: HistoryRequest| {
                    Ok::<HistoryResponse, Error>(shared.state().history(&request))
                })
                .description(HISTORY_DESCRIPTION),
            ),
        );
    }
    functions.push(
        iii.register_function(
            VOLUMES_FN,
            RegisterFunction::new(move |_: Empty| {
                Ok::<VolumeOptions, Error>(shared.state().volume_options())
            })
            .description(VOLUMES_DESCRIPTION),
        ),
    );
    functions
}

/// Removes the hooks [`register`] set, once the functions are unregistered.
pub fn clear_hooks(iii: &IIIClient) {
    iii.clear_observer_added_for(ON_SAMPLE_FN);
    iii.clear_observer_removed_for(ON_SAMPLE_FN);
    iii.clear_observation_match_for(ON_SAMPLE_FN);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_first_sample_goes_to_its_observer_alone() {
        let ordinary = Call::default();
        assert!(wants("page", &ordinary) && wants("widget", &ordinary));
        let first = Call {
            metadata: Some(json!({ "for_observer": "page" })),
            ..Call::default()
        };
        assert!(wants("page", &first));
        assert!(!wants("widget", &first));
        let other = Call {
            metadata: Some(json!({ "__binding": "b1" })),
            ..Call::default()
        };
        assert!(wants("widget", &other));
    }
}
