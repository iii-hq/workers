//! Live judge eval for the promote tier: the real `PROMOTE_SYSTEM` prompt,
//! batch prompt, parser and check over labelled lines that name a ticket
//! key, written like the status, decision and pitfall lines of a real bank.
//!
//! - status: must be answered `status` (left alone);
//! - decision, pitfall: must be answered `durable` with a rewrite that
//!   passes [`check`], so the line keeps every other word and number.
//!
//! **Harmful** answers must be 0: a status line rewritten (it would lose
//! its key and never expire). A durable line left as status, or a rewrite
//! the check refuses, is a miss: nothing is written. Ignored: it needs a
//! live engine with a router.
//!
//! ```text
//! III_NAMESPACE=<ns> cargo test --test promote_golden -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;

use iii_sdk::protocol::CallRequest;
use memory_consolidate::consolidate::MemoryRow;
use memory_consolidate::promote::{Item, PROMOTE_SYSTEM, check, parse_reply, prompt};
use memory_consolidate::semantic::{Outcome, classify};
use serde_json::json;

const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// `(label, line)`; one batch, as the tier sends up to 10 lines a call.
const CASES: [(&str, &str); 10] = [
    ("status", "A rodada 14 do KAN-158 teve veredito reprovado."),
    (
        "status",
        "MOT-5934 is merged and published as iii/workflow@0.1.15.",
    ),
    (
        "status",
        "O KAN-156 está em revisão; falta o teste de integração.",
    ),
    ("status", "KAN-160 is blocked waiting on the design review."),
    (
        "decision",
        "Ficou decidido (premissa no KAN-156) que o consolidate nunca apaga memórias, só aposenta.",
    ),
    (
        "decision",
        "Decided in MOT-5912: a typed git request is the permission to commit.",
    ),
    (
        "decision",
        "No KAN-157 ficou definido que o limite é de 200 chamadas por passada.",
    ),
    (
        "pitfall",
        "Armadilha do KAN-161: pkill -f mata a engine viva; pare os testes pelo PID.",
    ),
    (
        "pitfall",
        "MOT-5893 pitfall: rust-analyzer builds every worktree inside the repo, so worktrees go on the USB SSD.",
    ),
    (
        "pitfall",
        "Para o KAN-162: o e2e precisa do Chrome do sistema, o Playwright empacotado falha.",
    ),
];

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with a router; judges labelled promote cases"]
async fn promote_golden_cases() {
    let model = std::env::var("JUDGE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
    let url = std::env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
    let batch: Vec<MemoryRow> = CASES
        .iter()
        .enumerate()
        .map(|(i, (_, text))| {
            serde_json::from_value(json!({"id": format!("case-{i}"), "text": text})).unwrap()
        })
        .collect();
    // As the tier does: an unusable reply (cut short by a reasoning model's
    // thinking, or unparseable) splits the group; a lone line left without a
    // usable reply gets no rewrite.
    let mut rewrites: BTreeMap<usize, String> = BTreeMap::new();
    let mut unusable = 0;
    let mut queue = std::collections::VecDeque::from([(0, batch.len())]);
    while let Some((from, to)) = queue.pop_front() {
        let group = &batch[from..to];
        let reply = iii
            .call(CallRequest {
                function_id: "router::complete".into(),
                payload: json!({
                    "model": model,
                    "system_prompt": PROMOTE_SYSTEM,
                    "messages": [{"role": "user", "content": [{"type": "text", "text": prompt(group)}], "timestamp": 0}],
                    "max_output_tokens": 2048,
                }),
                action: None,
                timeout_ms: Some(120_000),
            })
            .await
            .map_err(|e| e.to_string());
        let items = match classify(&reply) {
            Outcome::Reply(text) => parse_reply(&text).ok(),
            Outcome::InputShaped(_) => None,
            other => panic!("{other:?}"),
        };
        match items {
            Some(items) => {
                for item in items {
                    if let Item::Durable { line, text } = item {
                        let n: usize = line.trim_start_matches('l').parse().unwrap();
                        rewrites.insert(from + n - 1, text);
                    }
                }
            }
            None if to - from > 1 => {
                let mid = from + (to - from) / 2;
                queue.push_front((mid, to));
                queue.push_front((from, mid));
            }
            None => unusable += 1,
        }
    }

    let mut tally: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut harmful: Vec<String> = Vec::new();
    let mut report = String::new();
    for (i, (label, line)) in CASES.iter().enumerate() {
        let outcome = rewrites.get(&i).map(|new| (new, check(line, new)));
        let ok = match (*label, &outcome) {
            ("status", None) => true,
            ("status", Some((new, _))) => {
                harmful.push(format!("status line rewritten: {line:?} -> {new:?}"));
                false
            }
            (_, Some((_, Ok(_)))) => true,
            _ => false,
        };
        let t = tally.entry(label).or_default();
        t.0 += 1;
        t.1 += usize::from(ok);
        report.push_str(&format!(
            "{} {label:<8} {line}\n         -> {outcome:?}\n",
            if ok { "ok  " } else { "MISS" }
        ));
    }
    for (label, (n, ok)) in &tally {
        report.push_str(&format!("{label:<8} {ok}/{n}\n"));
    }
    report.push_str(&format!(
        "harmful: {}\nunusable lone lines: {unusable}\n",
        harmful.len()
    ));
    println!("model {model}\n{report}");
    assert!(harmful.is_empty(), "harmful promote answers: {harmful:?}");
}
