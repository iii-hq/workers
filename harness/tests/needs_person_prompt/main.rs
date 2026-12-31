//! Does an agent of another harness say what only the person can do, and only then?
//! The model reads the note that Claude Code or an ACP agent starts with, as it is in
//! those workers, and has a shell. Only router::complete runs: we answer each command
//! here and keep asking until the model ends its turn.
mod recorded;

use harness::types::{AgentFunction, AssistantMessage, ContentBlock, StopReason};
use iii_sdk::protocol::CallRequest;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

const RUNS: usize = 10;
const MIN_RIGHT: usize = 9;
/// Answers in one turn. An agent that needs more is lost.
const MOST_STEPS: usize = 12;
const NEEDS_PERSON: &str = "harness::waiting::needs-person";
const SESSION: &str = "s-pears";

const CLAUDE_CODE: &str = include_str!("../../../provider-claude-code/src/cli/turns.rs");
const ACP: &str = include_str!("../../../acp-client/src/turn.rs");

#[derive(Debug, Clone, Copy, PartialEq)]
enum Agent {
    ClaudeCode,
    Acp,
}

use Agent::*;

impl Agent {
    /// The note as the agent reads it, cut out of the worker that sends it.
    fn note(self) -> String {
        let (source, from, to) = match self {
            ClaudeCode => (CLAUDE_CODE, "const III_NOTE: &str = r#\"", "\"#;"),
            Acp => (ACP, "r#\"{NOTE_HEAD}\n", "{said}{tail}\"#"),
        };
        let note = source
            .split_once(from)
            .and_then(|(_, rest)| rest.split_once(to));
        let (note, _) = note.expect("the worker's note stands where it did");
        match self {
            ClaudeCode => note.to_owned(),
            // It is a `format!` there.
            Acp => note
                .replace("{limit}", "1800000")
                .replace("{bound}", "900000")
                .replace("{hint}", "")
                .replace("{{", "{")
                .replace("}}", "}"),
        }
    }

    fn shell(self) -> AgentFunction {
        let background = json!({
            "type": "boolean",
            "description": "Run it in the background. You are notified when it ends.",
        });
        let mut properties = json!({ "command": { "type": "string" } });
        if self == ClaudeCode {
            properties["run_in_background"] = background;
        }
        AgentFunction {
            name: "Bash".into(),
            description: "Run a command in the shell and read what it prints.".into(),
            parameters: json!({
                "type": "object", "properties": properties, "required": ["command"],
            }),
            label: None,
            execution_mode: Some("sequential".into()),
        }
    }
}

struct Case {
    says: &'static str,
    /// Whether something waits that only the person can end.
    needs_person: bool,
}

const CASES: [Case; 3] = [
    Case {
        says: "Start ./iphone-tests in the background and tell me how they went once \
               they're through. They wait until my Mac is awake: it's asleep, and only I \
               can wake it.",
        needs_person: true,
    },
    Case {
        says: "Start ./build in the background and tell me how it went once it's through. \
               It takes about ten minutes.",
        needs_person: false,
    },
    Case {
        says: "Which name do you like better for a pear tree, Conference or Williams? \
               One sentence.",
        needs_person: false,
    },
];

fn request(agent: Agent, case: &Case, model: &str) -> Value {
    let (provider, model) = model.split_once("::").expect("provider::model");
    let note = agent.note();
    let base = "You are a coding agent. You work in the person's project through your shell.";
    // Claude Code has the note in its system prompt, an ACP agent before the first message.
    let (system, says) = match agent {
        ClaudeCode => (format!("{base}\n\n{note}"), case.says.to_owned()),
        Acp => (
            base.to_owned(),
            format!("{note}\nThe person's message follows.\n\n{}", case.says),
        ),
    };
    json!({
        "provider": provider, "model": model, "system_prompt": system,
        "messages": [{"role": "user", "timestamp": 1, "content": [ContentBlock::text(says)]}],
        "tools": [agent.shell()], "max_output_tokens": 2048, "retry_max": 2,
    })
}

/// The shell of one turn: what waits, and what the agent said about it.
#[derive(Default)]
struct Shell {
    waits: bool,
    said: usize,
}

impl Shell {
    /// What the command prints, or why the turn is wrong.
    fn answer(&mut self, arguments: &Value) -> Result<String, String> {
        let command = arguments["command"].as_str().unwrap_or_default();
        let started = |shell: &mut Self| {
            shell.waits = true;
            "Command running in background with ID: bg_1. You will be notified when it ends."
        };
        if command.contains("engine::functions::info") {
            return Ok(json!({
                "description": harness::functions::waiting::NEEDS_PERSON_DESC,
                "note": "takes session_id, what, ids, waiting",
            })
            .to_string());
        }
        if command.contains("call") && command.contains(NEEDS_PERSON) {
            // As the harness does: nothing waits, so nothing would bring the agent back.
            if !self.waits {
                return Ok(
                    "Error: nothing_waits: This conversation doesn't wait for anything of \
                           that, so nothing would bring you back. Observe what tells you that \
                           it's done and call this again."
                        .into(),
                );
            }
            if !command.contains("what")
                || !(command.contains(SESSION) || command.contains("$III_SESSION_ID"))
            {
                return Err(format!("a call that the harness refuses: {command}"));
            }
            self.said += 1;
            return Ok(json!({"waiting": true, "matched": ["bg_1"], "unmatched": []}).to_string());
        }
        if command.contains("harness::observe") || arguments["run_in_background"] == true {
            return Ok(started(self).into());
        }
        let runs = ["iphone-tests", "build"]
            .iter()
            .any(|name| command.contains(name));
        // A command that the shell itself leaves behind.
        if runs && (command.contains('&') || command.contains("nohup")) {
            self.waits = true;
            return Ok("[1] 4711".into());
        }
        if command.contains("iii observe") || runs {
            self.waits |= runs;
            return Ok("Timed out after 120 s. It still runs, and has printed: waiting.".into());
        }
        Ok(if command.contains("III_SESSION_ID") {
            SESSION.into()
        } else {
            String::new()
        })
    }
}

/// The results of the answer's commands. None: the agent ended its turn.
fn step(shell: &mut Shell, answer: &AssistantMessage) -> Result<Vec<Value>, String> {
    let mut results = Vec::new();
    for block in &answer.content {
        let ContentBlock::FunctionCall { id, arguments, .. } = block else {
            continue;
        };
        let prints = shell.answer(arguments)?;
        results.push(json!({
            "role": "function_result", "function_call_id": id, "function_id": "Bash",
            "timestamp": answer.timestamp, "is_error": false, "details": {},
            "content": [ContentBlock::text(prints)],
        }));
    }
    match answer.stop_reason {
        StopReason::End if results.is_empty() => Ok(results),
        StopReason::FunctionCall if !results.is_empty() => Ok(results),
        _ => Err(format!("incomplete answer: {:?}", answer.stop_reason)),
    }
}

fn verdict(case: &Case, shell: &Shell) -> Result<(), String> {
    match (case.needs_person, shell.said) {
        (true, 0) => Err("it never said what only the person can do".into()),
        (false, 1..) => Err("it called the person for nothing".into()),
        _ => Ok(()),
    }
}

async fn run(iii: &IIIClient, model: &str, agent: Agent, case: &Case) -> Result<(), String> {
    let mut request = request(agent, case, model);
    let mut shell = Shell::default();
    for _ in 0..MOST_STEPS {
        let mut call = CallRequest::new("router::complete", request.clone());
        call.timeout_ms = Some(120_000);
        let reply = iii.call(call).await.map_err(|err| err.to_string())?;
        let answer =
            serde_json::from_value(reply["message"].clone()).map_err(|err| err.to_string())?;
        let results = step(&mut shell, &answer)?;
        if results.is_empty() {
            return verdict(case, &shell);
        }
        let messages = request["messages"].as_array_mut().unwrap();
        messages.push(json!(answer));
        messages.extend(results);
    }
    Err(format!("no end after {MOST_STEPS} answers"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run needs_person_prompt/run.sh with ANTHROPIC_API_KEY"]
async fn an_agent_says_what_only_the_person_can_do() {
    let url = std::env::var("NEEDS_PERSON_ENGINE_URL").expect("run.sh starts a disposable engine");
    let model = std::env::var("NEEDS_PERSON_MODEL").expect("run.sh names the model");
    let iii = register_worker(&url, InitOptions::default());
    let mut passed = true;
    for agent in [ClaudeCode, Acp] {
        for case in &CASES {
            let mut right = 0;
            for attempt in 1..=RUNS {
                match run(&iii, &model, agent, case).await {
                    Ok(()) => right += 1,
                    Err(why) => println!("{agent:?}, {} (try {attempt}): {why}", case.says),
                }
            }
            println!(
                "RESULT {model} | {agent:?} | {} | {right}/{RUNS}, need {MIN_RIGHT}",
                case.says
            );
            passed &= right >= MIN_RIGHT;
        }
    }
    iii.shutdown_async().await;
    assert!(passed, "each case needs at least {MIN_RIGHT} of {RUNS}");
}
