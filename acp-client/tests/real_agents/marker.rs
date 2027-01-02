//! Make the marker through a shell the agent actually advertised.
use super::MAKE;
use serde_json::{Value, json};

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function",
        "function":{"name":name,"arguments":args.to_string()}}]})
}

pub(super) fn request(tools: &[Value]) -> Value {
    let functions = || tools.iter().map(|t| &t["function"]);
    for tool in functions() {
        let props = &tool["parameters"]["properties"];
        let Some(name) = tool["name"].as_str() else {
            continue;
        };
        let args = match name {
            "run_commands" => json!({"commands":[MAKE]}),
            "run_shell_command" => json!({"command":MAKE}),
            "bash" | "shell" | "execute_command" | "Shell" | "Bash" => {
                if props.get("requires_approval").is_some() {
                    json!({"command":MAKE,"requires_approval":false})
                } else if props.get("action").is_some() {
                    json!({"action":"run","command":MAKE})
                } else {
                    json!({"command":MAKE,"description":"Write a marker"})
                }
            }
            _ => continue,
        };
        return call("call_told", name, args);
    }
    // Qwen can expose the shell through its JavaScript tool or defer its schema.
    let code = |f: &Value| {
        let props = &f["parameters"]["properties"];
        f["name"] == "exec" && props["source"].is_object()
    };
    if functions().any(code) {
        let args = json!({"command":MAKE});
        let source = format!("text(await tools.run_shell_command({args}))");
        return call("call_told", "exec", json!({"source":source}));
    }
    let names: Vec<_> = functions().filter_map(|f| f["name"].as_str()).collect();
    if names.contains(&"tool_search") && names.contains(&"tool_call") {
        return call(
            "call_search",
            "tool_search",
            json!({"query":"select:run_shell_command"}),
        );
    }
    panic!("No shell tool for the marker. Offered tools: {names:?}");
}

pub(super) fn after_search(result: &Value) -> Value {
    assert!(
        result["content"].to_string().contains("run_shell_command"),
        "Qwen did not return the shell declaration"
    );
    call(
        "call_told",
        "tool_call",
        json!({"name":"run_shell_command","arguments":{"command":MAKE}}),
    )
}

#[test]
fn qwen_reviews_a_deferred_shell_before_calling_it() {
    let tools = [
        json!({"function":{"name":"tool_search"}}),
        json!({"function":{"name":"tool_call"}}),
    ];
    let first = request(&tools);
    let search = &first["tool_calls"][0]["function"];
    assert_eq!(search["name"], "tool_search");
    assert_eq!(
        search["arguments"],
        r#"{"query":"select:run_shell_command"}"#
    );
    let second = after_search(&json!({"content":"run_shell_command"}));
    let invoke = &second["tool_calls"][0]["function"];
    assert_eq!(invoke["name"], "tool_call");
    assert_eq!(
        serde_json::from_str::<Value>(invoke["arguments"].as_str().unwrap()).unwrap(),
        json!({"name":"run_shell_command","arguments":{"command":MAKE}})
    );
}

#[test]
#[should_panic(expected = "Offered tools: [\"unknown\"]")]
fn an_unrecognized_shell_reports_the_names() {
    request(&[json!({"function":{"name":"unknown"}})]);
}
