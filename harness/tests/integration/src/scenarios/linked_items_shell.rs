//! INT-081 — the pull requests that an agent opens with `gh` are linked to its
//! chat, over the real engine, the real session worker and the real shell
//! worker (`ide`): from a command that runs while the agent waits, and from a
//! background job once the agent asks for it.
//!
//! `gh` is a stand-in on the shell worker's PATH that speaks as the real one:
//! the address on its output, everything else on that of errors. Twice it fails
//! after a `cat` of a body that names somebody else's pull request, once with
//! the script's own end and once hidden behind a later command. Neither links
//! anything. The controlled function hears of the job's end and of the second
//! link, and the agent is held until each.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::evidence_data::RunEvidence;
use crate::fixtures::{GATE_ACTION, OBSERVE_ACTION, ScenarioFixture};

const ID: &str = "INT-081";
const MESSAGE: &str = "Open the pull requests for the till and the sign.";
const REPLY: &str = "Both pull requests are open.";
const EXEC: &str = "shell::exec";
const EXEC_BG: &str = "shell::exec_bg";
const STATUS: &str = "shell::status";
const WATCHER: &str = "{{run_id}}::heard";
const FOLDER: &str = "/tmp/{{run_id}}";
const JOB: &str = "{{run_id}}-sign";
const START: &str = "watching";
const ENDED: &str = "job-ended";
const LINKED: &str = "linked";
const OTHERS: &str = "https://github.com/acme/shop/pull/7";
const TILL: &str = "https://github.com/acme/shop/pull/482";
const SIGN: &str = "https://github.com/acme/shop/pull/483";

/// `gh pr create --head <branch> …`, as gh 2 answers it.
const GH: &str = r#"#!/bin/sh
[ "$1 $2 $3" = "pr create --head" ] || { echo "unknown command" >&2; exit 2; }
echo "Creating pull request for $4 into main in acme/shop" >&2
echo >&2
case "$4" in
  till) echo "https://github.com/acme/shop/pull/482" ;;
  sign) echo "https://github.com/acme/shop/pull/483" ;;
  *)
    echo "pull request create failed: GraphQL: No commits between main and $4 (createPullRequest)" >&2
    exit 1
    ;;
esac
"#;

/// `script`, as an agent runs one.
fn bash(script: &str) -> Value {
    json!({ "command": "bash", "args": ["-c", script], "cwd": FOLDER })
}

fn gh(branch: &str) -> Value {
    json!({ "command": "gh", "args": ["pr", "create", "--head", branch, "--fill"], "cwd": FOLDER })
}

/// The agent's calls, one a generation, and the gate each is held at.
fn calls() -> [(&'static str, Value, Option<&'static str>); 5] {
    let mut job = gh("sign");
    job["job_id"] = json!(JOB);
    let refused = "cat body.md; gh pr create --head refused --body-file body.md";
    [
        (EXEC, bash(refused), Some(START)),
        (EXEC, bash(&format!("{refused}; echo done")), None),
        (EXEC, gh("till"), None),
        (EXEC_BG, job, None),
        (STATUS, json!({ "job_id": JOB }), Some(ENDED)),
    ]
}

pub(super) fn scenario() -> ScenarioFixture {
    let request = |messages: Request| {
        messages
            .turn_request()
            // The runtime context names the folder.
            .system_prompt_regex("(?s).+")
            .tools_subset([])
    };
    let watcher = ControlledFunction::new(WATCHER, "Hear of the job's end and the second link.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "ok": true }));
    let mut body = json!({ "command": "tee", "args": ["body.md"], "cwd": FOLDER });
    body["stdin"] = json!(format!("Like this one:\n{OTHERS}\n"));
    let done = json!({ "exit_code": 0 });
    let mut scenario = Scenario::new(
        ID,
        "linked-items-shell",
        "The pull requests that gh opens in the real shell worker, in a command and in a \
         background job, are linked to the agent's chat as created; one that a failing script \
         only showed is not.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .worker("ide")
    .program("gh", GH)
    .setup_call(
        EXEC,
        json!({ "command": "mkdir", "args": [FOLDER] }),
        done.clone(),
    )
    .setup_call(EXEC, body, done)
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-081")
            .metadata(json!({ "fs_scope": { "root": FOLDER } }))
            .allow_id(EXEC)
            .allow_id(EXEC_BG)
            .allow_id(STATUS),
    )
    .function(watcher)
    .expect_traces(1)
    .probe_observe_after(
        0,
        "shell::on-job-finished",
        json!({ "job_id": JOB }),
        WATCHER,
    )
    .probe_after(
        0,
        OBSERVE_ACTION,
        json!({
            "function_id": "session::on-meta-updated",
            "filters": {
                "input.session_id": { "$eq": "{{session_id}}" },
                "input.metadata.linked_items.1": { "$exists": true }
            },
            "target": WATCHER
        }),
    )
    .probe_after(0, GATE_ACTION, json!({ "gate": START }))
    .probe_after_target_calls(1, GATE_ACTION, json!({ "gate": ENDED }))
    .probe_after_target_calls(2, GATE_ACTION, json!({ "gate": LINKED }))
    .probe_after(1, EXEC, json!({ "command": "rm", "args": ["-r", FOLDER] }));
    let calls = calls();
    let last = calls.len() as u64 + 1;
    for (at, (function_id, arguments, gate)) in calls.into_iter().enumerate() {
        let step = at as u64 + 1;
        let messages = Request::new().messages_subset([Message::user(MESSAGE)]);
        let mut generation = Generation::new(step).expect(request(messages));
        if let Some(gate) = gate {
            generation = generation.gate(gate);
        }
        scenario = scenario.generation(generation.respond(Response::function_call_raw(
            &format!("call-{step}"),
            function_id,
            arguments,
            8,
            4,
        )));
    }
    scenario
        .generation(
            Generation::new(last)
                .expect(request(
                    Request::new().messages_subset([Message::user(MESSAGE)]),
                ))
                .gate(LINKED)
                .respond(Response::text(REPLY, 12, 3)),
        )
        .verify(|run| {
            answered(run)?;
            links_only_what_was_opened(&run.meta_updates)?;
            run.expect_assistant_texts([REPLY])?;
            run.expect_no_duplicate_messages()
        })
        .build()
}

/// The shell worker's answers are the ones the links are read from.
fn answered(run: &RunEvidence) -> anyhow::Result<()> {
    let mut ends = Vec::new();
    for result in run.function_results(EXEC) {
        let printed = result["details"]["stdout"].as_str().unwrap_or_default();
        ends.push((
            result["details"]["exit_code"].as_i64(),
            printed.contains(OTHERS),
            printed.contains(TILL),
        ));
    }
    let wanted = [
        (Some(1), true, false),
        (Some(0), true, false),
        (Some(0), false, true),
    ];
    anyhow::ensure!(ends == wanted, "the commands ended otherwise: {ends:?}");
    let results = run.function_results(STATUS);
    let [status] = results.as_slice() else {
        anyhow::bail!("one {STATUS} result, got {}", results.len());
    };
    let job = &status["details"]["job"];
    anyhow::ensure!(
        job["status"] == "finished" && job["stdout"].as_str().is_some_and(|out| out.contains(SIGN)),
        "the job printed its pull request: {status}"
    );
    Ok(())
}

/// The chat's links, in every one of its metadata's `updates`.
fn links_only_what_was_opened(updates: &[Value]) -> anyhow::Result<()> {
    let mut most: Vec<&str> = Vec::new();
    for update in updates {
        let items = update["metadata"]["linked_items"].as_array();
        let mut linked = Vec::new();
        for item in items.into_iter().flatten() {
            let url = item["url"].as_str().unwrap_or_default();
            anyhow::ensure!(
                [TILL, SIGN].contains(&url) && item["source"] == "created",
                "nothing but what gh opened is linked, as created: {item}"
            );
            linked.push(url);
        }
        if linked.len() > most.len() {
            most = linked;
        }
    }
    most.sort_unstable();
    anyhow::ensure!(most == [TILL, SIGN], "both are linked: {most:?}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(urls: &[&str]) -> Value {
        let items: Vec<Value> = urls
            .iter()
            .map(|url| json!({ "url": url, "source": "created" }))
            .collect();
        json!({ "metadata": { "linked_items": items } })
    }

    #[test]
    fn both_and_nothing_else_is_linked() {
        let is_right = |updates: &[Value]| links_only_what_was_opened(updates).is_ok();
        assert!(is_right(&[
            json!({ "metadata": {} }),
            update(&[TILL]),
            update(&[TILL, SIGN])
        ]));
        assert!(!is_right(&[update(&[TILL])]));
        assert!(!is_right(&[update(&[OTHERS]), update(&[TILL, SIGN])]));
    }

    #[test]
    fn the_agent_waits_for_the_job_and_for_the_links() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.extra_workers, ["ide"]);
        assert_eq!(fixture.programs.len(), 1);
        let steps: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.function_id.as_str(), action.after_target_calls))
            .collect();
        assert_eq!(
            steps,
            [
                (OBSERVE_ACTION, None),
                (OBSERVE_ACTION, None),
                (GATE_ACTION, None),
                (GATE_ACTION, Some(1)),
                (GATE_ACTION, Some(2)),
                (EXEC, None)
            ]
        );
    }

    /// The stand-in speaks as the real one, on the right streams.
    #[test]
    fn gh_says_the_address_only_when_it_opened_one() {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join("gh");
        std::fs::write(&script, GH).unwrap();
        let run = |branch: &str| {
            let args = ["pr", "create", "--head", branch, "--fill"];
            let mut shell = std::process::Command::new("sh");
            shell.arg(&script).args(args).output().unwrap()
        };
        let till = run("till");
        assert!(till.status.success());
        assert_eq!(String::from_utf8(till.stdout).unwrap(), format!("{TILL}\n"));
        let refused = run("refused");
        assert_eq!((refused.status.code(), refused.stdout.len()), (Some(1), 0));
        assert!(
            String::from_utf8(refused.stderr)
                .unwrap()
                .contains("create failed")
        );
    }
}
