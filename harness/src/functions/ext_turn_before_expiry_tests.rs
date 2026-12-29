//! Another agent's idle conversation compacts while it is still cached
//! (`compaction::before_expiry`), over the foreign-turn mock of
//! `ext_turn_tests.rs`.
use super::*;
use crate::compaction::before_expiry::foreign_turn_ended;
use crate::config::IdleCompaction;

const HOUR: i64 = 3_600_000;
const LEAD: i64 = 120_000;

/// S1's agent, which takes `/compact`, and the setting.
async fn agent(idle: IdleCompaction) -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
            "capabilities": { "compact": true } }),
    );
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.compaction.idle = idle;
    *stack.deps.config.write().await = Arc::new(cfg);
    stack
}

/// A turn that ends with `used` tokens, cached for another `lasts`.
async fn answers(stack: &Stack, text: &str, used: u64, lasts: i64) -> String {
    let turn = send_text(stack, text).await.turn_id;
    let context = json!({ "used": used, "size": 1_000_000,
        "cache_expires_at_ms": AgentMessage::now_ms() + lasts });
    let progress = json!({ "session_id": "s1", "turn_id": turn, "kind": "progress",
        "context": context });
    report(&stack.deps, report_req(progress)).await.unwrap();
    complete_turn(stack, &turn).await;
    turn
}

/// As if that turn had ended nearly an hour ago: its cache ends in `left`.
async fn an_hour_later(stack: &Stack, left: i64) {
    let record = stack.record("s1").await;
    let mut last = reported_context(&stack.deps, &record).await.unwrap();
    last.timestamp = AgentMessage::now_ms() + left - HOUR;
    last.cache_expires_at_ms = Some(AgentMessage::now_ms() + left);
    foreign_turn_ended(&stack.deps, &last);
}

fn ran(stack: &Stack) -> Vec<String> {
    let turns = stack.calls("acp-fake::harness::turn");
    let text = |turn: &Value| {
        turn["message"]["content"][0]["text"]
            .as_str()
            .map(str::to_string)
    };
    turns.iter().filter_map(text).collect()
}

async fn compacts(stack: &Stack) -> bool {
    for _ in 0..60 {
        if ran(stack).last().is_some_and(|text| text == "/compact") {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    false
}

// Prevents: a long conversation being read from scratch the next day though
// the setting says to compact it while it is cached; and the row it leaves
// reading as something the person wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_quiet_conversation_compacts_before_its_cache_ends() {
    let stack = agent(IdleCompaction::BeforeCacheExpires).await;
    let turn = answers(&stack, "hello", 216_000, HOUR).await;
    assert!(stack.deps.before_expiry.is_waiting("s1"), "its end waits");
    an_hour_later(&stack, LEAD + 200).await;
    assert_eq!(ran(&stack), ["hello"], "not before");
    assert!(compacts(&stack).await);
    let row = stack.appended("s1").pop().unwrap();
    assert_eq!(row["entry_id"], format!("e_idle_compact_{turn}"));
    assert_eq!(row["origin"]["idle_compaction"], true);

    // The compaction's own end starts no other one.
    let compaction = stack.record("s1").await.turn_id;
    complete_turn(&stack, &compaction).await;
    an_hour_later(&stack, LEAD).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(ran(&stack), ["hello", "/compact"]);
}

// Prevents: a conversation somebody works in, one that is short or cached for
// minutes only, or one that is put away, compacting by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_else_compacts_an_agents_conversation() {
    for case in [
        "short",
        "minutes",
        "archived",
        "went on",
        "stopped",
        "queued",
        "asks",
        "never",
        "on return",
        "cannot",
    ] {
        let idle = match case {
            "never" => IdleCompaction::Never,
            "on return" => IdleCompaction::OnReturn,
            _ => IdleCompaction::BeforeCacheExpires,
        };
        let stack = agent(idle).await;
        let used = if case == "short" { 199_000 } else { 216_000 };
        let lasts = if case == "minutes" { 300_000 } else { HOUR };
        answers(&stack, "hello", used, lasts).await;
        let waits = !matches!(case, "short" | "minutes");
        assert_eq!(stack.deps.before_expiry.is_waiting("s1"), waits, "{case}");
        if !waits {
            continue;
        }
        an_hour_later(&stack, LEAD + 200).await;
        let key = (SCOPE.to_string(), "s1".to_string());
        match case {
            "archived" => stack.data.lock().unwrap().metadata = json!({ "archived_at": 1 }),
            "went on" => drop(send_text(&stack, "and the docs").await),
            "stopped" => {
                let mut data = stack.data.lock().unwrap();
                data.state.get_mut(&key).unwrap()["status"] = json!("cancelled");
            }
            "queued" => stack.data.lock().unwrap().fail_queue_list = true,
            "asks" => stack.data.lock().unwrap().fail_ask_list = true,
            "cannot" => {
                let mut data = stack.data.lock().unwrap();
                data.describe.get_mut("acp-fake").unwrap()["capabilities"] = json!({});
            }
            _ => {}
        }
        assert!(!compacts(&stack).await, "{case}");
    }
}

// Prevents: a daily schedule paying for its whole conversation every day with
// the default setting, and a person's own turn being compacted by it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schedules_turn_in_an_agents_conversation_compacts_with_the_default() {
    for scheduled in [true, false] {
        let stack = agent(IdleCompaction::OnReturn).await;
        stack.data.lock().unwrap().schedules = json!({ "schedules": [{
            "enabled": true, "next_at": AgentMessage::now_ms() + 24 * HOUR,
            "owner": { "kind": "chat", "session_id": "s1" },
        }] });
        answers(&stack, "hello", 216_000, HOUR).await;
        crate::functions::send::inject_from(
            &stack.deps,
            "s1",
            AgentMessage::user_text("The daily report is due."),
            Some("fire-1"),
            Some(&json!({ "notification": true, "binding": "b-1" })),
            scheduled,
        )
        .await
        .unwrap();
        let turn = stack.record("s1").await.turn_id;
        complete_turn(&stack, &turn).await;
        an_hour_later(&stack, LEAD).await;
        assert_eq!(compacts(&stack).await, scheduled);
    }
}
