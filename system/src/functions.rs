//! The worker's functions.
//!
//! | Function | Request | Response |
//! |---|---|---|
//! | `system::snapshot` | `{}` | everything now, and what does not change |
//! | `system::history` | `{series, window}` | `{window, step_s, end_at, series}` |
//! | `system::on-sample` | observable, private | each sample: `{at, values}` |
//! | `system::volumes` | `{}` | `{options: [{value, label, detail}]}` |
//! | `system::gpus`, `system::interfaces`, `system::disks`, `system::sensors` | `{}` | `{options: [{value, label, detail?}]}` |
//! | `system::on-processes` | observable, private | every 3 s while observed: `{at, processes}` |
//! | `system::on-workers` | observable, private | every 3 s while observed: `{at, workers}` |
//! | `system::on-containers` | observable, private | every 3 s while observed: `{at, containers}` |
//! | `system::trouble` | `{}` | what the machine runs out of: `{at, phase, event_id, troubles}` |
//! | `system::on-trouble` | observable, private | when a trouble begins, lasts or ends: `{at, phase, event_id, troubles, over?}` |
//!
//! `system::native-ui` (the System page) is registered by
//! [`crate::native_ui`].

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Call, IIIClient, Match, Observer, RegisterFunction};
use serde_json::Value;

use crate::model::{
    ContainersEvent, Empty, HistoryRequest, HistoryResponse, Options, ProcessesEvent, SampleEvent,
    Snapshot, TroubleEvent, WorkersEvent,
};
use crate::sampler::{ON_SAMPLE_FN, Shared};
use crate::streams::{Kind, Streams};
use crate::watch::{ON_TROUBLE_FN, TROUBLE_FN, Watch};

pub const SNAPSHOT_FN: &str = "system::snapshot";
pub const HISTORY_FN: &str = "system::history";
pub const VOLUMES_FN: &str = "system::volumes";
pub const GPUS_FN: &str = "system::gpus";
pub const INTERFACES_FN: &str = "system::interfaces";
pub const DISKS_FN: &str = "system::disks";
pub const SENSORS_FN: &str = "system::sensors";

pub const SNAPSHOT_DESCRIPTION: &str = "The machine the engine runs on, now: host (name, OS, kernel, \
     arch, uptime), CPU (model, threads, usage %, each core's %, MHz, load), memory and swap \
     (bytes), every temperature sensor (°C and its limit), fans (RPM), power (W of the GPUs and \
     the CPU package), pressure (% of the time tasks stalled on CPU, memory, I/O), the battery, \
     NVMe health (wear, writes, errors, hours; or why it cannot be read), GPUs (busy %, VRAM, \
     °C), disks (read/write B/s, busy %), volumes (bytes), physical network interfaces (rx/tx \
     B/s) and the virtual ones by name.";

pub const HISTORY_DESCRIPTION: &str = "History of the machine's series for a window: 1m (a point a \
     second, only while system::on-sample is observed), 15m (10 s), 1h (1 min) or 24h (15 min). \
     Keys: cpu, ram, swap, gpu, vram, space, psi.cpu, psi.mem, psi.io, battery (%), load, temp \
     (°C), power.gpu (every GPU), power.cpu (W), disk.read, disk.write, net.rx, net.tx (B/s), \
     and <key>:<device> per device (cpu:3, temp:nvme0, temp:gpu:card1, fan:gpu:card1 in RPM, \
     gpu:card1, power.gpu:card1, space:/, net.rx:enp8s0). A series the machine lacks is absent. \
     Empty series: all. Gaps are null; memory only, a restart starts empty.";

pub const ON_SAMPLE_DESCRIPTION: &str = "One call per sample of the machine: { at, values: { <key>: \
     number } } with the keys of system::history. Observed, the worker samples every second and \
     each new observer gets the current sample at once; unobserved, every 10 seconds. Takes no \
     args. Only the system worker calls it.";

pub const VOLUMES_DESCRIPTION: &str = "The volumes (real filesystems, one per device, / first) as \
     options: { options: [{ value: <mount point>, label, detail: '<fs> · <used> of <size>' }] }.";

pub const GPUS_DESCRIPTION: &str = "The GPUs as options: { options: [{ value: '', label: \
     'Automatic', detail: 'the GPU with the most memory' } (the gpu series), then each GPU, that \
     one first: { value: <id in gpu:<id>>, label: <name>, detail: <memory, e.g. '16 GB'> }] }; \
     empty without a GPU.";

pub const INTERFACES_DESCRIPTION: &str = "The physical network interfaces as options: { options: \
     [{ value: '', label: 'All interfaces' } (the net.rx series), then each: { value: <id in \
     net.rx:<id>>, label, detail?: 'Wi-Fi' | 'Ethernet · 1 Gb/s' }] }; empty without one.";

pub const DISKS_DESCRIPTION: &str = "The physical disks as options: { options: [{ value: '', \
     label: 'All disks' } (the disk.read series), then each: { value: <id in disk.read:<id>>, \
     label, detail?: '<model> · <size>' }] }; empty without one.";

pub const SENSORS_DESCRIPTION: &str = "The temperature sensors as options, the CPU's first: { \
     options: [{ value: <id in temp:<id>>, label, detail?: 'limit 89 °C' }] }.";

pub const ON_PROCESSES_DESCRIPTION: &str = "Every 3 seconds while observed (and never otherwise): \
     { at, processes: [{ pid, name, cpu, mem }] }, the 10 processes using the most CPU and the \
     10 using the most memory, by CPU. cpu is % of one core (can pass 100), mem resident bytes. \
     Only the system worker calls it.";

pub const ON_WORKERS_DESCRIPTION: &str = "Every 3 seconds while observed (and never otherwise): \
     { at, workers: [{ name, kind: 'worker' | 'engine', pids, cpu, mem }] }, what each iii worker \
     connected to the engine (and the engine) uses with every process it started: cpu % of one \
     core, mem resident bytes. Only the system worker calls it.";

pub const ON_CONTAINERS_DESCRIPTION: &str = "Every 3 seconds while observed (and never \
     otherwise): { at, containers: [{ id, name, cpu, mem }], unsupported? }, each container's \
     cgroup (Docker, Podman, systemd-nspawn, LXC): cpu % of one core, mem bytes. unsupported: \
     true without cgroup v2 or without a container runtime (and on macOS). Only the system \
     worker calls it.";

pub const TROUBLE_DESCRIPTION: &str = "What the machine runs out of now: { at, phase: 'ongoing' | \
     'calm', event_id, troubles: [{ event_id, phase: 'ongoing', kind: \
     'memory' | 'disk' | 'cpu', since, mount?, available?, total?, users }] }, empty while all is \
     well. Busy is not trouble: memory and cpu count once work waits for them, disk once little is \
     left where iii works. users: at most three that use the most of it now, { kind: 'chat' | \
     'worker' | 'engine' | 'process', name, session_id?, processes, cpu (% of one core), mem \
     (bytes) }; the largest, not proven to be the cause: say so, and stop nothing without the \
     person's word. Empty for a disk. Observe system::on-trouble first, filter on input.phase \
     for 'began', then read system::trouble once. A shortage already there is ongoing.";

pub const ON_TROUBLE_DESCRIPTION: &str = "A call when the machine runs out of memory, disk or \
     CPU, when that is over, and every 30 seconds in between. Filter on input.phase: 'began' \
     before 'over' before 'ongoing' before 'calm'. troubles lists current shortages, over the \
     ones that ended. Each item keeps its event_id on repeats. A scan adds users in an ongoing \
     update. A new observer gets ongoing or calm at once. Observe first, then read system::trouble \
     once: a shortage already there is ongoing, so a 'began' filter misses it. Takes no args. \
     Only the system worker calls it.";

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

/// Counts the observers of one observable function (`on_added`,
/// `on_removed`) and gives each new one its first event alone.
fn observe_hooks(
    iii: &IIIClient,
    function_id: &'static str,
    on_added: impl Fn(&str) + Send + Sync + Clone + 'static,
    on_accepted: impl Fn(&str) + Send + Sync + Clone + 'static,
    on_removed: impl Fn(&str) + Send + Sync + Clone + 'static,
) {
    {
        let on_removed = on_removed.clone();
        iii.on_observer_added_for(function_id, move |observer: Observer| {
            let (on_added, on_accepted, on_removed) =
                (on_added.clone(), on_accepted.clone(), on_removed.clone());
            async move {
                on_added(observer.id());
                tracing::debug!(observer = %observer.id(), function_id, "observed");
                // Active once this hook returns: wait for that, then wake
                // the loop to serve it.
                tokio::spawn(async move {
                    match observer.accepted().await {
                        Ok(()) => on_accepted(observer.id()),
                        Err(error) => {
                            tracing::debug!(observer = %observer.id(), %error, "observer not accepted");
                            on_removed(observer.id());
                        }
                    }
                });
                Ok(())
            }
        });
    }
    iii.on_observer_removed_for(function_id, move |observer: Observer| {
        let on_removed = on_removed.clone();
        async move {
            on_removed(observer.id());
            tracing::debug!(observer = %observer.id(), function_id, "observer removed");
        }
    });
    iii.on_observation_match_for(
        function_id,
        Match::predicate(|observer, call| wants(observer.id(), call)),
    );
}

/// An observable function: it returns the event it is called with, which
/// its observers observe. A `Value` passes by move, uncopied, on the
/// worker's own calls.
fn observable<T: schemars::JsonSchema>(
    iii: &IIIClient,
    function_id: &str,
    description: &str,
) -> FunctionRef {
    iii.register_function(
        function_id,
        RegisterFunction::new(|event: Value| Ok::<Value, Error>(event))
            .request_format(schema::<T>())
            .response_format(schema::<T>())
            .description(description)
            .private(),
    )
}

/// Sets the hooks of the observable functions (count the observers, serve
/// each new one its first event), then registers every function.
pub fn register(
    iii: &IIIClient,
    shared: Arc<Shared>,
    streams: Arc<Streams>,
    watch: Arc<Watch>,
) -> Vec<FunctionRef> {
    {
        let (a, b, c) = (watch.clone(), watch.clone(), watch.clone());
        observe_hooks(
            iii,
            ON_TROUBLE_FN,
            move |id| a.observer_added(id),
            move |id| b.observer_accepted(id),
            move |id| c.observer_removed(id),
        );
    }
    {
        let (a, b, c) = (shared.clone(), shared.clone(), shared.clone());
        observe_hooks(
            iii,
            ON_SAMPLE_FN,
            move |id| a.observer_added(id),
            move |id| b.observer_accepted(id),
            move |id| c.observer_removed(id),
        );
    }
    for kind in Kind::ALL {
        let (a, b, c) = (streams.clone(), streams.clone(), streams.clone());
        observe_hooks(
            iii,
            kind.function_id(),
            move |id| a.observer_added(kind, id),
            move |id| b.observer_accepted(kind, id),
            move |id| c.observer_removed(kind, id),
        );
    }

    let mut functions = vec![
        observable::<SampleEvent>(iii, ON_SAMPLE_FN, ON_SAMPLE_DESCRIPTION),
        observable::<ProcessesEvent>(iii, Kind::Processes.function_id(), ON_PROCESSES_DESCRIPTION),
        observable::<WorkersEvent>(iii, Kind::Workers.function_id(), ON_WORKERS_DESCRIPTION),
        observable::<ContainersEvent>(
            iii,
            Kind::Containers.function_id(),
            ON_CONTAINERS_DESCRIPTION,
        ),
        observable::<TroubleEvent>(iii, ON_TROUBLE_FN, ON_TROUBLE_DESCRIPTION),
    ];
    {
        let client = iii.clone();
        functions.push(
            iii.register_function(
                TROUBLE_FN,
                RegisterFunction::new_async(move |_: Empty| {
                    let (client, watch) = (client.clone(), watch.clone());
                    async move { Ok::<TroubleEvent, Error>(watch.now(&client).await) }
                })
                .description(TROUBLE_DESCRIPTION),
            ),
        );
    }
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
    type Lister = fn(&mut crate::sampler::State) -> Options;
    let listers: [(&str, &str, Lister); 5] = [
        (VOLUMES_FN, VOLUMES_DESCRIPTION, |s| s.volume_options()),
        (GPUS_FN, GPUS_DESCRIPTION, |s| s.gpu_options()),
        (INTERFACES_FN, INTERFACES_DESCRIPTION, |s| {
            s.interface_options()
        }),
        (DISKS_FN, DISKS_DESCRIPTION, |s| s.disk_options()),
        (SENSORS_FN, SENSORS_DESCRIPTION, |s| s.sensor_options()),
    ];
    for (id, description, list) in listers {
        let shared = shared.clone();
        functions.push(
            iii.register_function(
                id,
                RegisterFunction::new(move |_: Empty| {
                    Ok::<Options, Error>(list(&mut shared.state()))
                })
                .description(description),
            ),
        );
    }
    functions
}

/// Removes the hooks [`register`] set, once the functions are unregistered.
pub fn clear_hooks(iii: &IIIClient) {
    let ids = [ON_SAMPLE_FN, ON_TROUBLE_FN]
        .into_iter()
        .chain(Kind::ALL.map(Kind::function_id));
    for id in ids {
        iii.clear_observer_added_for(id);
        iii.clear_observer_removed_for(id);
        iii.clear_observation_match_for(id);
    }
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
