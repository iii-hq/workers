//! `--manifest`: the worker's functions and their formats, without
//! connecting.

use serde::Serialize;
use serde_json::Value;

use crate::functions::{
    DISKS_DESCRIPTION, DISKS_FN, GPUS_DESCRIPTION, GPUS_FN, HISTORY_DESCRIPTION, HISTORY_FN,
    INTERFACES_DESCRIPTION, INTERFACES_FN, ON_CONTAINERS_DESCRIPTION, ON_PROCESSES_DESCRIPTION,
    ON_SAMPLE_DESCRIPTION, ON_WORKERS_DESCRIPTION, SENSORS_DESCRIPTION, SENSORS_FN,
    SNAPSHOT_DESCRIPTION, SNAPSHOT_FN, VOLUMES_DESCRIPTION, VOLUMES_FN,
};
use crate::model::{
    ContainersEvent, Empty, HistoryRequest, HistoryResponse, Options, ProcessesEvent, SampleEvent,
    Snapshot, WorkersEvent,
};
use crate::resources::{
    CAPABILITIES_DESCRIPTION, CAPABILITIES_FN, Capabilities, PORTS_DESCRIPTION, PORTS_FN, Ports,
    PortsRequest, STOP_DESCRIPTION, STOP_FN, StopRequest, StopResponse, USAGE_DESCRIPTION,
    USAGE_FN, Usage, UsageRequest,
};
use crate::sampler::ON_SAMPLE_FN;
use crate::streams::{ON_CONTAINERS_FN, ON_PROCESSES_FN, ON_WORKERS_FN};

#[derive(Serialize)]
pub struct ModuleManifest {
    pub name: &'static str,
    pub functions: Vec<FunctionManifest>,
}

#[derive(Serialize)]
pub struct FunctionManifest {
    pub id: &'static str,
    pub description: &'static str,
    pub request_format: Value,
    pub response_format: Value,
    /// Only this worker calls it; anyone may observe it.
    pub private: bool,
}

fn schema<T: schemars::JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

pub fn build_manifest() -> ModuleManifest {
    let function = |id, description, request_format, response_format, private| FunctionManifest {
        id,
        description,
        request_format,
        response_format,
        private,
    };
    ModuleManifest {
        name: "system",
        functions: vec![
            function(
                SNAPSHOT_FN,
                SNAPSHOT_DESCRIPTION,
                schema::<Empty>(),
                schema::<Snapshot>(),
                false,
            ),
            function(
                HISTORY_FN,
                HISTORY_DESCRIPTION,
                schema::<HistoryRequest>(),
                schema::<HistoryResponse>(),
                false,
            ),
            function(
                ON_SAMPLE_FN,
                ON_SAMPLE_DESCRIPTION,
                schema::<SampleEvent>(),
                schema::<SampleEvent>(),
                true,
            ),
            function(
                VOLUMES_FN,
                VOLUMES_DESCRIPTION,
                schema::<Empty>(),
                schema::<Options>(),
                false,
            ),
            function(
                GPUS_FN,
                GPUS_DESCRIPTION,
                schema::<Empty>(),
                schema::<Options>(),
                false,
            ),
            function(
                INTERFACES_FN,
                INTERFACES_DESCRIPTION,
                schema::<Empty>(),
                schema::<Options>(),
                false,
            ),
            function(
                DISKS_FN,
                DISKS_DESCRIPTION,
                schema::<Empty>(),
                schema::<Options>(),
                false,
            ),
            function(
                SENSORS_FN,
                SENSORS_DESCRIPTION,
                schema::<Empty>(),
                schema::<Options>(),
                false,
            ),
            function(
                ON_PROCESSES_FN,
                ON_PROCESSES_DESCRIPTION,
                schema::<ProcessesEvent>(),
                schema::<ProcessesEvent>(),
                true,
            ),
            function(
                ON_WORKERS_FN,
                ON_WORKERS_DESCRIPTION,
                schema::<WorkersEvent>(),
                schema::<WorkersEvent>(),
                true,
            ),
            function(
                ON_CONTAINERS_FN,
                ON_CONTAINERS_DESCRIPTION,
                schema::<ContainersEvent>(),
                schema::<ContainersEvent>(),
                true,
            ),
            function(
                USAGE_FN,
                USAGE_DESCRIPTION,
                schema::<UsageRequest>(),
                schema::<Usage>(),
                false,
            ),
            function(
                PORTS_FN,
                PORTS_DESCRIPTION,
                schema::<PortsRequest>(),
                schema::<Ports>(),
                false,
            ),
            function(
                CAPABILITIES_FN,
                CAPABILITIES_DESCRIPTION,
                schema::<PortsRequest>(),
                schema::<Capabilities>(),
                false,
            ),
            function(
                STOP_FN,
                STOP_DESCRIPTION,
                schema::<StopRequest>(),
                schema::<StopResponse>(),
                false,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_lists_the_functions_with_their_formats() {
        let v = serde_json::to_value(build_manifest()).unwrap();
        assert_eq!(v["name"], "system");
        let ids: Vec<&str> = v["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            [
                "system::snapshot",
                "system::history",
                "system::on-sample",
                "system::volumes",
                "system::gpus",
                "system::interfaces",
                "system::disks",
                "system::sensors",
                "system::on-processes",
                "system::on-workers",
                "system::on-containers",
                "system::processes::usage",
                "system::ports::list",
                "system::capabilities",
                "system::processes::stop",
            ]
        );
        for f in v["functions"].as_array().unwrap() {
            let id = f["id"].as_str().unwrap();
            assert_eq!(f["private"], id.contains("::on-"), "{id}");
        }
        let history = &v["functions"][1];
        assert_eq!(
            history["request_format"]["properties"]["window"]["$ref"],
            "#/definitions/WindowName"
        );
        assert!(history["response_format"]["properties"]["series"].is_object());
        let on_sample = &v["functions"][2];
        assert_eq!(on_sample["private"], true);
        let snapshot = &v["functions"][0]["response_format"]["properties"];
        for key in [
            "at", "host", "cpu", "memory", "temps", "fans", "power", "pressure", "battery", "ssd",
            "gpus", "disks", "volumes", "net",
        ] {
            assert!(snapshot[key].is_object(), "snapshot schema lacks {key}");
        }
    }
}
