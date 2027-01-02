//! What the engine and the server list publish for a workers-only entry.
//! Calls still use the original listing, including its declared arguments.

use super::{ErrorCode, ServerView, Spec, Target, Value, Wanted, WantedSet, json, wire};
use crate::host::FunctionDef;
use crate::reconcile::tool_response_format;

#[derive(Default)]
pub(super) struct Listing {
    pub origin: Value,
    pub functions: WantedSet,
}

impl Spec {
    pub(super) fn origin(&self) -> Value {
        let mut entry = self.raw.clone();
        if let Some(fields) = entry.as_object_mut() {
            fields.remove("workers_only");
        }
        entry
    }

    pub(super) fn only_discovery_changed(&self, next: &Self) -> bool {
        self.checked.entry.is_some()
            && next.checked.entry.is_some()
            && self.origin() == next.origin()
    }
}

fn hints(annotations: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "readOnlyHint",
        "destructiveHint",
        "idempotentHint",
        "openWorldHint",
    ] {
        if let Some(value) = annotations[key].as_bool() {
            out[key] = json!(value);
        }
    }
    out
}

pub(super) fn for_workers(server: &str, listing: &WantedSet) -> WantedSet {
    let mut registrations = WantedSet::new();
    for (id, wanted) in listing {
        if wanted.target == Target::UiRead {
            continue;
        }
        let mut mcp = json!({"server": server});
        if let Target::Tool { name, .. } = &wanted.target {
            mcp["tool"] = json!(name);
            if let Some(annotations) = wanted.def.metadata.pointer("/mcp/annotations") {
                let flags = hints(annotations);
                if flags != json!({}) {
                    mcp["annotations"] = flags;
                }
            }
        }
        let def = FunctionDef {
            id: id.clone(),
            description: format!("For workers only. Calls the `{server}` MCP server."),
            request_format: json!({"type": "object", "additionalProperties": true}),
            response_format: tool_response_format(),
            metadata: json!({"internal": true, "mcp": mcp}),
        };
        registrations.insert(
            id.clone(),
            Wanted {
                def,
                target: wanted.target.clone(),
            },
        );
    }
    registrations
}

fn error_message(code: ErrorCode) -> String {
    let code = wire(code);
    format!("MCP server error ({}).", code.as_str().unwrap_or_default())
}

impl ServerView {
    pub(super) fn for_workers(mut self) -> Self {
        self.protocol_version = None;
        self.server_info = None;
        self.skipped.clear();
        for tool in &mut self.tools {
            tool.annotations = tool.annotations.as_ref().map(hints);
        }
        for prompt in &mut self.prompts {
            prompt.title = None;
        }
        if let Some(error) = &mut self.error {
            error.message = error_message(error.code);
        }
        for error in [
            &mut self.list_errors.prompts,
            &mut self.list_errors.templates,
        ]
        .into_iter()
        .flatten()
        {
            *error = error_message(ErrorCode::ListFailed);
        }
        self
    }
}
