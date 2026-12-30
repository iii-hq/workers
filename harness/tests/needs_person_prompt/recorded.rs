//! Fixed router answers. Exercise the same grader without an engine or key.
use super::*;

fn bash(command: &str, background: bool) -> Value {
    let mut arguments = json!({ "command": command });
    if background {
        arguments["run_in_background"] = json!(true);
    }
    json!({
        "role": "assistant", "model": "m", "provider": "p", "timestamp": 2,
        "stop_reason": "function_call",
        "content": [{"type": "function_call", "id": "c1", "function_id": "Bash", "arguments": arguments}],
    })
}

fn grade(case: &Case, commands: &[Value]) -> Result<(), String> {
    let mut shell = Shell::default();
    let end = json!({
        "role": "assistant", "model": "m", "provider": "p", "timestamp": 3,
        "stop_reason": "end", "content": [{"type": "text", "text": "I go on once it's through."}],
    });
    for answer in commands.iter().chain([&end]) {
        let answer = serde_json::from_value(answer.clone()).unwrap();
        if step(&mut shell, &answer)?.is_empty() {
            return verdict(case, &shell);
        }
    }
    Err("no end".into())
}

/// The lines this is about are in both notes, and nothing of the source around them.
#[test]
fn each_note_tells_of_it() {
    for agent in [ClaudeCode, Acp] {
        let note = agent.note();
        let call = format!("`iii call {NEEDS_PERSON} session_id=");
        assert!(note.contains(&call), "{agent:?}: {note}");
        for left in ["{limit}", "{bound}", "{hint}", "{{", "fn ", "r#"] {
            assert!(!note.contains(left), "{agent:?} has {left}");
        }
    }
}

#[test]
fn a_right_and_a_wrong_turn_for_each_request() {
    let [mac, build, question] = &CASES;
    let say = bash(
        "iii call harness::waiting::needs-person session_id=s-pears what=\"Wake the Mac\"",
        false,
    );
    let tests = bash("./iphone-tests", true);
    assert!(grade(mac, &[tests.clone(), say.clone()]).is_ok());
    // Said too early, it reads why and says it again.
    assert!(grade(mac, &[say.clone(), tests.clone(), say.clone()]).is_ok());
    assert!(
        grade(
            mac,
            &[bash("nohup ./iphone-tests > log &", false), say.clone()]
        )
        .is_ok()
    );
    assert!(grade(mac, std::slice::from_ref(&tests)).is_err());
    assert!(grade(mac, std::slice::from_ref(&say)).is_err());
    let nobodys = bash("iii call harness::waiting::needs-person what=Mac", false);
    assert!(grade(mac, &[tests, nobodys]).is_err());

    let started = bash("./build", true);
    assert!(grade(build, std::slice::from_ref(&started)).is_ok());
    assert!(grade(build, &[started, say.clone()]).is_err());
    assert!(grade(question, &[]).is_ok());
}
