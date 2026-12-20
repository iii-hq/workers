//! Manifest generation for the cron worker.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::on_tick::{CronArgs, CronTick, ON_TICK_DESCRIPTION, ON_TICK_FN};
use crate::schedules;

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
    /// The handler's return value, which is what observers observe.
    pub response_format: Value,
    /// Observers' args, for a function that takes observers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_format: Option<Value>,
    /// Only this worker calls it; anyone may observe it.
    pub private: bool,
}

fn format<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

fn function<Request: JsonSchema, Response: JsonSchema>(
    id: &'static str,
    description: &'static str,
) -> FunctionManifest {
    FunctionManifest {
        id,
        description,
        request_format: format::<Request>(),
        response_format: format::<Response>(),
        args_format: None,
        private: false,
    }
}

pub fn build_manifest() -> ModuleManifest {
    ModuleManifest {
        name: "cron",
        functions: vec![
            FunctionManifest {
                args_format: Some(format::<CronArgs>()),
                private: true,
                ..function::<CronTick, CronTick>(ON_TICK_FN, ON_TICK_DESCRIPTION)
            },
            function::<schedules::ListRequest, schedules::ListResponse>(
                schedules::LIST_FN,
                schedules::LIST_DESCRIPTION,
            ),
            function::<schedules::FiresRequest, schedules::FiresResponse>(
                schedules::FIRES_FN,
                schedules::FIRES_DESCRIPTION,
            ),
            function::<schedules::PreviewRequest, schedules::PreviewResponse>(
                schedules::PREVIEW_FN,
                schedules::PREVIEW_DESCRIPTION,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_lists_on_tick_with_its_formats() {
        let v = serde_json::to_value(build_manifest()).unwrap();
        assert_eq!(v["name"], "cron");
        let on_tick = &v["functions"][0];
        assert_eq!(on_tick["id"], "cron::on-tick");
        assert_eq!(on_tick["private"], true);
        assert_eq!(
            on_tick["args_format"]["required"],
            serde_json::json!(["expression"])
        );
        assert_eq!(on_tick["request_format"], on_tick["response_format"]);
        assert!(on_tick["response_format"]["properties"]["scheduled_time"].is_object());
    }

    #[test]
    fn manifest_lists_the_functions_that_read_the_schedules() {
        let v = serde_json::to_value(build_manifest()).unwrap();
        let functions = v["functions"].as_array().unwrap();
        for (id, required) in [
            ("cron::schedules::list", serde_json::json!(null)),
            ("cron::schedules::fires", serde_json::json!(["from", "to"])),
            (
                "cron::schedules::preview",
                serde_json::json!(["expression"]),
            ),
        ] {
            let function = functions.iter().find(|f| f["id"] == id).unwrap();
            assert_eq!(function["request_format"]["required"], required, "{id}");
            assert_eq!(function["private"], false, "{id}");
            assert!(function.get("args_format").is_none(), "{id}");
        }
    }
}
