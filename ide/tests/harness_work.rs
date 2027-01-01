//! What the harness asks this worker for a chat's list of commands and servers, in the same
//! calls its own engine test makes (`harness/tests/waiting_engine.rs`): one file, so
//! neither side can change what it says without the other's test noticing.

use ide::background::{self, BackgroundJob, State, Via};
use ide::job_events::{JobFinishedEvent, ON_JOB_FINISHED_FN};
use ide::servers::{self, ListRequest, ServersAnswer, StopRequest, StopResponse, StopState};
use serde::Serialize;
use serde_json::Value;

fn work(name: &str) -> Value {
    let file = include_str!("../../harness/tests/fixtures/shell_work.json");
    let work: Value = serde_json::from_str(file).unwrap();
    work[name].clone()
}

fn says(answer: impl Serialize) -> Value {
    serde_json::to_value(answer).unwrap()
}

#[test]
fn the_jobs_of_a_chat_and_the_stop_of_one() {
    let list = work("list_jobs");
    assert_eq!(list["function_id"], background::LIST_FN);
    let asked: background::ListRequest = serde_json::from_value(list["payload"].clone()).unwrap();
    let answer = background::ListAnswer {
        jobs: vec![BackgroundJob {
            id: "dev@1".into(),
            job_id: "dev".into(),
            session_id: asked.session_ids[0].clone(),
            tool_call_id: None,
            command: "npm run dev".into(),
            program: "npm".into(),
            group: Some("42-1".into()),
            description: None,
            state: State::Running,
            exit_code: None,
            stopped_by: None,
            started_at_ms: 1,
            ended_at_ms: None,
            stop_requested_at_ms: None,
            last_line: None,
            bytes: 0,
            rev: 1,
        }],
        now_ms: 2,
    };
    assert_eq!(says(answer), list["answer"]);

    let stop = work("stop_job");
    assert_eq!(stop["function_id"], background::STOP_FN);
    let asked: background::StopRequest = serde_json::from_value(stop["payload"].clone()).unwrap();
    let answer = background::StopAnswer {
        id: asked.id,
        state: State::Stopping,
        via: Via::Signal,
    };
    assert_eq!(says(answer), stop["answer"]);
}

#[test]
fn the_servers_and_the_stop_of_one() {
    let list = work("list_servers");
    assert_eq!(list["function_id"], servers::LIST_FN);
    serde_json::from_value::<ListRequest>(list["payload"].clone()).unwrap();
    // Nothing is lost on the way through the real type: it knows every field.
    let answer: ServersAnswer = serde_json::from_value(list["answer"].clone()).unwrap();
    assert_eq!(says(answer), list["answer"]);

    let stop = work("stop_server");
    assert_eq!(stop["function_id"], servers::STOP_FN);
    let asked: StopRequest = serde_json::from_value(stop["payload"].clone()).unwrap();
    assert!(asked.asked);
    let answer = StopResponse {
        state: StopState::Stopped,
    };
    assert_eq!(says(answer), stop["answer"]);
}

#[test]
fn what_says_that_one_ended() {
    let finished = work("job_finished");
    assert_eq!(finished["function_id"], ON_JOB_FINISHED_FN);
    let event: JobFinishedEvent = serde_json::from_value(finished["event"].clone()).unwrap();
    assert_eq!(says(event), finished["event"]);

    let changed = work("servers_changed");
    assert_eq!(changed["function_id"], servers::ON_CHANGED_FN);
    let event: ServersAnswer = serde_json::from_value(changed["event"].clone()).unwrap();
    assert_eq!(says(event), changed["event"]);
}
