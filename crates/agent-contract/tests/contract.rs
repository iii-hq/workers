use agent_contract::{Finding, Outcome, run};
use anyhow::Result;
use serde_json::Value;

async fn pine(fault: &str, only: Option<&str>) -> Result<Vec<Finding>> {
    let mut script: Value = serde_json::from_str(include_str!("../examples/pine.json"))?;
    if let Some(key) = only {
        script
            .as_object_mut()
            .unwrap()
            .retain(|k, _| k == "discovery" || k == key);
    }
    let bin = env!("CARGO_BIN_EXE_pine").replace('\'', "'\"'\"'");
    run(
        &format!("'{bin}' {fault}"),
        "pine",
        serde_json::from_value(script)?,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires III_ENGINE_BIN and the chat workers"]
async fn good_worker() -> Result<()> {
    let rows = pine("", None).await?;
    assert_eq!(rows.len(), 24);
    for row in rows {
        assert_eq!(row.outcome, Outcome::Pass, "{row:?}")
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires III_ENGINE_BIN and the chat workers"]
async fn broken_workers() -> Result<()> {
    for (fault, case, words) in [
        ("wrong-namespace", "discovery", "namespace"),
        ("late-accept", "reply", "10 seconds"),
        ("no-report", "reply", "Report the end"),
        ("writes-after-end", "reply", "after the end"),
        ("stop-ignored", "slow", "report cancelled"),
        ("frozen-plan", "plan", "step did not finish"),
        ("double-meter", "usage", "one reading"),
        ("lost-reset", "usage", "reset time"),
        ("wrong-effort", "effort", "wrong effort"),
        ("lost-picture", "picture", "picture bytes"),
        ("repeat-report", "restart", "one interruption report"),
        ("keep-session", "hand_over", "reopened the released"),
        ("no-key", "chat_key", "did not register"),
        ("skip-history", "take_over", "did not receive the earlier"),
        (
            "repeat-history",
            "take_over",
            "received the earlier chat again",
        ),
    ] {
        let rows = pine(fault, Some(case)).await?;
        let failures: Vec<_> = rows
            .iter()
            .filter(|row| row.outcome == Outcome::Fail)
            .collect();
        assert_eq!(failures.len(), 1, "{fault}: {rows:?}");
        assert_eq!(failures[0].case, case, "{fault}: {rows:?}");
        assert!(failures[0].message.contains(words), "{fault}: {rows:?}");
        assert!(rows.iter().any(|f| f.case == "ask"
            && f.outcome == Outcome::Open
            && f.message == "no script for it"));
    }
    Ok(())
}

#[test]
fn required_gaps_block() {
    for (case, outcome, blocking) in [
        ("reply", Outcome::Open, true),
        ("discovery", Outcome::Open, true),
        ("slow", Outcome::Open, false),
        ("ask", Outcome::Miss, false),
        ("ask", Outcome::Fail, true),
        ("reply", Outcome::Pass, false),
    ] {
        assert_eq!(
            Finding {
                case,
                outcome,
                message: String::new()
            }
            .blocking(),
            blocking
        );
    }
}
