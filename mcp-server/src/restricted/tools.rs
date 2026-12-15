//! Each tool has a closed input shape. Only a read from the operator's
//! manifest can be a target. Discovery cannot grant permission to call it.
use super::Policy;
use crate::bus::Bus;
use serde_json::{Value, json};
use std::collections::HashSet;

type Reply = Result<Value, &'static str>;
const DENIED: &str = "Not an available read. This client cannot perform writes or approve calls.";
const CLOSED: &str = "Required agent policy unavailable. No read was made.";
const HELD: &str =
    "This call needs a person's approval. This client cannot resume approvals. Nothing ran.";
const INFO: &str = "engine::functions::info";
const PRE: &str = "harness::hook::on-pre-call";

pub(super) fn list() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,"annotations":{"readOnlyHint":true},
            "inputSchema":{"type":"object","additionalProperties":false,"properties":properties,"required":required}
        })
    };
    let string = json!({"type":"string","minLength":1});
    json!({"tools":[
        tool("search","Find reads by capability or worker name. Returns exact function ids and input fields.",json!({"query":string,"namespace":string,"offset":{"type":"integer","minimum":0}}),&[]),
        tool("describe","Read the input and output schemas of an available function.",json!({"function_id":string}),&["function_id"]),
        tool("call","Call one read by exact function id. No writes, observers, background calls or credentials.",json!({"function_id":string,"input":{"type":"object"}}),&["function_id"]),
        tool("skills","List worker instructions, or read one listed skill by exact id.",json!({"id":string}),&[]),
    ]})
}

pub(super) fn sensitive(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| {
            let key = k.to_ascii_lowercase().replace(['_', '-'], "");
            matches!(
                key.as_str(),
                "authorization"
                    | "cookie"
                    | "setcookie"
                    | "token"
                    | "accesstoken"
                    | "refreshtoken"
                    | "password"
                    | "apikey"
                    | "privatekey"
                    | "secret"
                    | "clientsecret"
                    | "idtoken"
            ) || sensitive(v)
        }),
        Value::Array(a) => a.iter().any(sensitive),
        Value::String(s) => {
            s.to_ascii_lowercase().contains("bearer ")
                || s.contains("PRIVATE KEY-----")
                || s.contains("secret://")
        }
        _ => false,
    }
}

struct Reader<'a, B> {
    bus: &'a B,
    policy: &'a Policy,
    session: &'a str,
}

impl<B: Bus> Reader<'_, B> {
    async fn check(&self, id: &str, input: &Value) -> Result<(), &'static str> {
        let observers = self
            .bus
            .call(
                "engine::observers::list",
                json!({"function_id":PRE}),
                Some(3000),
            )
            .await
            .map_err(|_| CLOSED)?;
        let hooks = observers["observers"].as_array().ok_or(CLOSED)?;
        let active = |target: &str| {
            hooks.iter().any(|h| {
                h["function_id"] == PRE
                    && h["namespace"] == "default"
                    && h["filters"] == json!({})
                    && if target == "approval::gate" {
                        h["args"].get("priority").is_none_or(|v| v == 0)
                    } else {
                        h["args"]["priority"].as_i64().is_some_and(|v| v < 0)
                    }
                    && h["state"] == "active"
                    && h["target"]["function_id"] == target
                    && (h["target"]["namespace"].is_null() || h["target"]["namespace"] == "default")
                    && h["args"]["functions"] == json!(["*"])
                    && h["args"]["on_error"] == "fail_closed"
                    && h["args"]["sessions"].is_null()
            })
        };
        if hooks.len() != 2 || !active(&self.policy.guard_function) || !active("approval::gate") {
            return Err(CLOSED);
        }
        let guard = self
            .bus
            .call(
                &self.policy.guard_function,
                json!({"session_id":self.session,"call":{"function_id":id,"namespace":"default"}}),
                Some(3000),
            )
            .await
            .map_err(|_| CLOSED)?;
        if guard["decision"] != "continue" || guard.get("mutations").is_some() {
            return Err(DENIED);
        }
        // Outside a harness turn there is no owner for a pending approval.
        // Ask the same ladder without creating an orphaned pending record.
        let request = json!({
            "session_id": self.session,
            "function_id": id,
            "namespace": "default",
            "implicit_namespace": "default",
            "arguments": input,
        });
        let gate = self
            .bus
            .call("approval::evaluate", request, Some(5000))
            .await
            .map_err(|_| CLOSED)?;
        match gate["verdict"].as_str() {
            Some("allow") => Ok(()),
            Some("needs_approval") => Err(HELD),
            Some("deny") => Err(DENIED),
            _ => Err(CLOSED),
        }
    }

    async fn read(&self, id: &str, input: Value) -> Reply {
        self.check(id, &input).await?;
        self.bus
            .call(id, input, Some(15000))
            .await
            .map_err(|_| "Read failed or timed out.")
    }

    fn visible(&self, row: &Value) -> bool {
        let Some(id) = row["function_id"].as_str() else {
            return false;
        };
        let Some(owner) = self.policy.reads.get(id) else {
            return false;
        };
        let m = &row["metadata"];
        row["namespace"] == "default"
            && row["worker_name"] == *owner
            && m["read_only"] == true
            && m.get("returns_credential").is_none()
            && m.get("on_behalf").is_none()
            && m["internal"] != true
            && row["private"] != true
            && (m["ui"]["visibility"].is_null()
                || m["ui"]["visibility"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == "model")))
    }

    async fn info(&self, id: &str) -> Reply {
        if !self.policy.reads.contains_key(id) {
            return Err(DENIED);
        }
        let row = self.read(INFO, json!({"function_id":id})).await?;
        if row["function_id"] != id || !self.visible(&row) {
            return Err(DENIED);
        }
        Ok(
            json!({"function_id":id,"description":row["description"],"input":row["request_schema"],"output":row["response_schema"]}),
        )
    }

    async fn search(&self, args: &Value) -> Reply {
        let q = args["query"].as_str().unwrap_or("").trim().to_lowercase();
        let ns = args["namespace"].as_str();
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let mut add = |id: &str| {
            if let Some(worker) = self.policy.reads.get(id)
                && ns.is_none_or(|n| n == worker)
                && seen.insert(id.to_owned())
            {
                ids.push(id.to_owned());
            }
        };
        if !q.is_empty() {
            add(&q);
            // Operator vocabulary supplements directory ranking. A hint can
            // only promote a read already present in the manifest.
            for (phrase, preferred) in &self.policy.hints {
                if !phrase.is_empty() && q.contains(&phrase.to_lowercase()) {
                    for id in preferred {
                        add(id)
                    }
                }
            }
            let search = "directory::search_functions";
            let payload = json!({"capabilities":[q]});
            self.check(search, &payload).await?;
            // A failed ranking read can fall back to worker names. A failed
            // policy check above must never take that path.
            let result = self
                .bus
                .call(search, payload, Some(15000))
                .await
                .unwrap_or(Value::Null);
            for group in result["workers"].as_array().into_iter().flatten() {
                for row in group["functions"].as_array().into_iter().flatten() {
                    if let Some(id) = row["function_id"].as_str() {
                        add(id)
                    }
                }
            }
        }
        for (id, worker) in &self.policy.reads {
            if q.is_empty() || ns.is_some() || id.contains(&q) || q.contains(worker) {
                add(id)
            }
        }
        let page = ids.iter().skip(offset).take(10).collect::<Vec<_>>();
        let next = (offset.saturating_add(10) < ids.len()).then(|| offset + 10);
        let mut items = Vec::new();
        if !page.is_empty() {
            let info = self.read(INFO, json!({"function_ids":page})).await?;
            let rows = info["functions"].as_array().ok_or(CLOSED)?;
            for id in page {
                if let Some(row) = rows
                    .iter()
                    .find(|r| r["function_id"] == *id && self.visible(r))
                {
                    let schema = &row["request_schema"];
                    let fields = schema["properties"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(name, field)| (name.clone(), field["type"].clone()))
                        .collect::<serde_json::Map<_, _>>();
                    items.push(json!({"function_id":id,"description":row["description"],"input":fields,"required":schema["required"]}))
                }
            }
        }
        Ok(json!({"items":items,"next_offset":next}))
    }

    async fn skills(&self, args: &Value) -> Reply {
        let listed = self.read("directory::skills::list", json!({})).await?;
        let mut ids = Vec::new();
        for skill in listed["skills"].as_array().ok_or(CLOSED)? {
            let Some(id) = skill["id"].as_str() else {
                continue;
            };
            if skill["disable_model_invocation"] == true
                || !self
                    .policy
                    .reads
                    .values()
                    .any(|worker| id == worker || id == format!("{worker}/index"))
            {
                continue;
            }
            if args["id"] == id {
                let doc = self
                    .read("directory::skills::get", json!({"id":id}))
                    .await?;
                if doc["id"] != id || doc["disable_model_invocation"] == true {
                    return Err(DENIED);
                }
                return Ok(json!({"id":id,"body":doc["body"]}));
            }
            ids.push(id)
        }
        if args.get("id").is_some() {
            return Err(DENIED);
        }
        Ok(json!({"skills":ids}))
    }
}

pub(super) async fn run<B: Bus>(bus: &B, policy: &Policy, session: &str, params: &Value) -> Reply {
    let r = Reader {
        bus,
        policy,
        session,
    };
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    let raw = args.as_object().ok_or(DENIED)?;
    let shape = list();
    let tool = shape["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == params["name"])
        .ok_or(DENIED)?;
    if raw.iter().any(
        |(k, v)| match tool["inputSchema"]["properties"][k]["type"].as_str() {
            Some("string") => v
                .as_str()
                .is_none_or(|s| s.trim().is_empty() || s.len() > 512),
            Some("integer") => !v.is_u64(),
            Some("object") => !v.is_object(),
            _ => true,
        },
    ) || sensitive(args)
    {
        return Err(DENIED);
    }
    match params["name"].as_str() {
        Some("search") => r.search(args).await,
        Some("skills") => r.skills(args).await,
        Some("describe") => r.info(args["function_id"].as_str().ok_or(DENIED)?).await,
        Some("call") => {
            let id = args["function_id"].as_str().ok_or(DENIED)?;
            let input = args.get("input").unwrap_or(&empty);
            if !policy.reads.contains_key(id) {
                return Err(DENIED);
            }
            r.info(id).await?;
            r.read(id, input.clone()).await
        }
        _ => Err(DENIED),
    }
}
