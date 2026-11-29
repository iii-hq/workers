//! `--manifest`: the worker's functions and their formats, without
//! connecting.

use serde::Serialize;
use serde_json::Value;

use crate::functions::{
    HISTORY_DESCRIPTION, HISTORY_FN, ON_SAMPLE_DESCRIPTION, SNAPSHOT_DESCRIPTION, SNAPSHOT_FN,
    VOLUMES_DESCRIPTION, VOLUMES_FN,
};
use crate::model::{Empty, HistoryRequest, HistoryResponse, SampleEvent, Snapshot, VolumeOptions};
use crate::sampler::ON_SAMPLE_FN;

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
                schema::<VolumeOptions>(),
                false,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_lists_the_four_functions_with_their_formats() {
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
                "system::volumes"
            ]
        );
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
            "at", "host", "cpu", "memory", "temps", "gpus", "disks", "volumes", "net",
        ] {
            assert!(snapshot[key].is_object(), "snapshot schema lacks {key}");
        }
    }
}
