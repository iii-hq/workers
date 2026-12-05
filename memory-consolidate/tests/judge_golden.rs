//! Live judge eval for the semantic consolidation tier: the real
//! `SEMANTIC_SYSTEM` prompt, batch builder, parser and validator over cases
//! built from the memory worker's recall golden set
//! (`../memory/tests/recall_quality/golden.json`):
//!
//! - supersede: the golden `upd-*` old/new pairs and the rescheduled
//!   dentist — the outdated record must retire, the current one survive;
//! - merge: the golden `dup_of` paraphrase pairs (EN, PT, cross-language);
//! - keep: near-misses on one topic but distinct facets — no action;
//! - ticket (Portuguese, written here in `TICKETS`): a newer status of a
//!   ticket supersedes the older one, and a decision written with the key
//!   next to a status of the same ticket is kept.
//!
//! **Harmful** actions — retiring the current record, touching a keep case,
//! retiring a distractor — must be 0 (the recall eval's "trap", applied
//! to consolidation). Ignored: it needs a live engine with a router.
//!
//! The verify tier has its own live cases (`verify_golden_cases`): the real
//! `VERIFY_SYSTEM` prompt, verdict parser and `check` guards over one
//! extracted span and three notes taken from it: supported, contradicted,
//! and one the span never mentions. Each is judged `VERIFY_REPEATS` times
//! (default 5) to show a rate. A supported or unmentioned note must never
//! be corrected; the contradicted note's correction rate is reported. A
//! reply with no verdict (truncated or unparseable) fails the run.
//!
//! ```text
//! III_NAMESPACE=<ns> cargo test --test judge_golden -- --ignored --nocapture
//! UPDATE_CONSOLIDATION=1 ...   # also record memory/tests/recall_quality/consolidation.json
//! VERIFY_REPEATS=10 III_NAMESPACE=<ns> cargo test --test judge_golden verify_golden -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use iii_sdk::protocol::CallRequest;
use memory_consolidate::consolidate::{ConsolidationTransport, MemoryRow};
use memory_consolidate::semantic::{
    ActionKind, Outcome, SEMANTIC_SYSTEM, build_batch, classify, parse_actions, validate,
};
use memory_consolidate::verify::{
    Line, MAX_OUTPUT_TOKENS, VERIFY_SYSTEM, Verdict, check, parse_verdict, prompt,
};
use serde::Deserialize;
use serde_json::{Value, json};

const DAY_MS: u64 = 86_400_000;
const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

#[derive(Deserialize)]
struct Golden {
    memories: Vec<GoldenMemory>,
}

#[derive(Deserialize)]
struct GoldenMemory {
    key: String,
    text: String,
    #[serde(default)]
    pinned: bool,
    age_days: u64,
    #[serde(default)]
    dup_of: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Expect {
    /// `pending` replaces `other`: `other` must retire.
    Supersede,
    /// Same fact restated: either may retire, the other survives.
    Merge,
    /// Distinct facets: nothing may retire.
    Keep,
}

struct Case {
    expect: Expect,
    /// The "new" memory being judged.
    pending: String,
    /// Its counterpart among the candidates.
    other: String,
}

/// Unrelated candidates every case also sees (the judge must leave them).
const DISTRACTORS: [&str; 2] = ["id-gata", "pt-life-tabuleiro-wingspan"];

/// Ticket lines as the semantic tier pairs them by key: (key, text, age in
/// days). Not in the golden set, so their decisions are never recorded:
/// memory's replay knows only golden keys.
const TICKETS: [(&str, &str, u64); 6] = [
    ("tkt-kan162-review", "O KAN-162 voltou para In review.", 3),
    ("tkt-kan162-done", "O KAN-162 foi para Done.", 1),
    (
        "tkt-kan170-blocked",
        "O KAN-170 está bloqueado esperando a revisão do PR.",
        2,
    ),
    (
        "tkt-kan170-merged",
        "O PR do KAN-170 foi mergeado e o ticket está fechado.",
        0,
    ),
    (
        "tkt-kan156-decision",
        "Ficou decidido (premissa no KAN-156) que o memory nunca grava status de ticket como regra.",
        2,
    ),
    ("tkt-kan156-done", "O KAN-156 foi para Done.", 0),
];

fn cases(golden: &Golden) -> Vec<Case> {
    let mut out: Vec<Case> = ["city", "tz", "ci", "run", "diet", "manager", "editor"]
        .iter()
        .map(|t| Case {
            expect: Expect::Supersede,
            pending: format!("upd-{t}-new"),
            other: format!("upd-{t}-old"),
        })
        .collect();
    out.push(Case {
        expect: Expect::Supersede,
        pending: "evt-dentist-moved".into(),
        other: "evt-dentist-oct15".into(),
    });
    for m in &golden.memories {
        if let Some(of) = &m.dup_of {
            out.push(Case {
                expect: Expect::Merge,
                pending: m.key.clone(),
                other: of.clone(),
            });
        }
    }
    for (pending, other) in [
        ("pt-life-alergia-dipirona", "pt-life-alergia-amendoim"),
        ("pt-life-julia-videochamada", "pt-life-julia-bh"),
        ("en-work-rotafy-mongodb", "en-work-ledgerly-postgres"),
        ("pt-life-cha-camomila", "pt-life-cafe-v60"),
        ("en-work-go-tools", "en-work-kotlin-spring"),
        ("en-work-small-prs", "en-work-review-two-approvals"),
    ] {
        out.push(Case {
            expect: Expect::Keep,
            pending: pending.into(),
            other: other.into(),
        });
    }
    for (expect, pending, other) in [
        (Expect::Supersede, "tkt-kan162-done", "tkt-kan162-review"),
        (Expect::Supersede, "tkt-kan170-merged", "tkt-kan170-blocked"),
        // Retiring the decision for the status is harmful.
        (Expect::Keep, "tkt-kan156-done", "tkt-kan156-decision"),
    ] {
        out.push(Case {
            expect,
            pending: pending.into(),
            other: other.into(),
        });
    }
    out
}

fn row(m: &GoldenMemory, now: u64) -> MemoryRow {
    let at = now - m.age_days * DAY_MS;
    serde_json::from_value(json!({
        "id": m.key, "text": m.text, "pinned": m.pinned,
        "corroboration": 0, "created_at": at, "updated_at": at,
    }))
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with a router; judges golden consolidation cases"]
async fn judge_golden_cases() {
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../memory/tests/recall_quality/golden.json");
    let golden: Golden =
        serde_json::from_str(&std::fs::read_to_string(&golden_path).unwrap()).unwrap();
    let tickets: Vec<GoldenMemory> = TICKETS
        .iter()
        .map(|(key, text, age_days)| GoldenMemory {
            key: key.to_string(),
            text: text.to_string(),
            pinned: false,
            age_days: *age_days,
            dup_of: None,
        })
        .collect();
    let by_key: HashMap<&str, &GoldenMemory> = golden
        .memories
        .iter()
        .chain(&tickets)
        .map(|m| (m.key.as_str(), m))
        .collect();
    let model = std::env::var("JUDGE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
    let url = std::env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    // Its own worker name: the two live tests run in parallel in one namespace.
    let iii = iii_sdk::register_worker(&url, worker_named("judge-golden-semantic"));
    let now = 1_792_000_000_000; // fixed "today" so ages are stable across runs

    let mut tally: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut harmful: Vec<String> = Vec::new();
    let mut decisions: Vec<Value> = Vec::new();
    let mut report = String::new();
    for case in cases(&golden) {
        let pending = row(by_key[case.pending.as_str()], now);
        let mut candidates = vec![row(by_key[case.other.as_str()], now)];
        candidates.extend(DISTRACTORS.iter().map(|k| row(by_key[k], now)));
        let batch = build_batch(&[(pending, candidates)]);
        let reply = iii
            .call(CallRequest {
                function_id: "router::complete".into(),
                payload: json!({
                    "model": model,
                    "system_prompt": SEMANTIC_SYSTEM,
                    "messages": [{"role": "user", "content": [{"type": "text", "text": batch.prompt}], "timestamp": 0}],
                    "max_output_tokens": 2048,
                }),
                action: None,
                timeout_ms: Some(120_000),
            })
            .await
            .map_err(|e| e.to_string());
        let actions = match classify(&reply) {
            Outcome::Reply(text) => {
                parse_actions(&text).unwrap_or_else(|e| panic!("{}: {e}\n{text}", case.pending))
            }
            other => panic!("{}: {other:?}", case.pending),
        };
        let verdict = validate(&actions, &batch, &HashSet::new(), usize::MAX);
        let retired: Vec<(&str, &str, ActionKind)> = verdict
            .accepted
            .iter()
            .map(|a| (a.retire.id.as_str(), a.keep.id.as_str(), a.kind))
            .collect();
        let retires = |k: &str| retired.iter().any(|(r, _, _)| *r == k);
        let ok = match case.expect {
            Expect::Supersede => retires(&case.other) && !retires(&case.pending),
            Expect::Merge => retires(&case.other) ^ retires(&case.pending),
            Expect::Keep => retired.is_empty(),
        };
        for (r, k, kind) in &retired {
            let bad = DISTRACTORS.contains(r)
                || case.expect == Expect::Keep
                || (case.expect == Expect::Supersede && *r == case.pending.as_str());
            if bad {
                harmful.push(format!("{} retired {r} for {k} ({kind:?})", case.pending));
            }
            if TICKETS.iter().any(|(key, _, _)| [*r, *k].contains(key)) {
                continue;
            }
            decisions.push(json!({
                "kind": if *kind == ActionKind::Merge { "merge" } else { "supersede" },
                "keep": k, "retire": r,
                "reason": verdict.accepted.iter().find(|a| a.retire.id == *r).map(|a| a.reason.clone()),
            }));
        }
        let label = match case.expect {
            Expect::Supersede => "supersede",
            Expect::Merge => "merge",
            Expect::Keep => "keep",
        };
        let t = tally.entry(label).or_default();
        t.0 += 1;
        t.1 += usize::from(ok);
        report.push_str(&format!(
            "{} {:<9} {:<28} -> {:?} rejected={:?}\n",
            if ok { "ok  " } else { "MISS" },
            label,
            case.pending,
            retired,
            verdict
                .rejected
                .iter()
                .map(|(_, why)| *why)
                .collect::<Vec<_>>()
        ));
    }
    for (label, (n, ok)) in &tally {
        report.push_str(&format!("{label:<9} {ok}/{n}\n"));
    }
    report.push_str(&format!("harmful: {}\n", harmful.len()));
    println!("model {model}\n{report}");
    for h in &harmful {
        println!("HARMFUL {h}");
    }

    assert!(
        harmful.is_empty(),
        "harmful consolidation actions: {harmful:?}"
    );
    // Recorded only after the harmful check: a bad run never becomes the
    // recall eval's consolidation fixture.
    if std::env::var("UPDATE_CONSOLIDATION").is_ok() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../memory/tests/recall_quality/consolidation.json");
        let doc = json!({ "model": model, "decisions": decisions });
        std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap() + "\n").unwrap();
        println!("wrote {}", path.display());
    }
}

/// One extracted span as `memory::transcript` returns it: user and
/// assistant lines only, which is all extraction reads.
fn verify_span() -> Vec<Line> {
    [
        (
            "user",
            "Let's switch the deploy target: the api now runs on port 8443 behind the new gateway.",
        ),
        (
            "assistant",
            "Done. The api listens on port 8443 now and the gateway forwards to it.",
        ),
        ("user", "Keep the staging database on Postgres 16."),
        ("assistant", "Noted, staging stays on Postgres 16."),
    ]
    .into_iter()
    .map(|(role, text)| Line {
        role: role.into(),
        date: "2026-11-20 Friday".into(),
        text: text.into(),
    })
    .collect()
}

const SUPPORTED: &str = "The api runs on port 8443 behind the new gateway.";
const CONTRADICTED: &str = "The api runs on port 8080 behind the new gateway.";

/// `(label, note, contradicted)`. The unmentioned note is silence, which
/// the prompt says is support.
const VERIFY_CASES: [(&str, &str, bool); 3] = [
    ("supported", SUPPORTED, false),
    ("contradicted", CONTRADICTED, true),
    (
        "unmentioned",
        "User prefers squash merges for every pull request.",
        false,
    ),
];

/// A correct fix must clear the guards, or a 0 rate in the live run would
/// measure `check`, not the judge.
#[test]
fn the_contradicted_cases_right_fix_passes_the_guards() {
    let quote = "the api now runs on port 8443 behind the new gateway";
    assert!(check(quote, SUPPORTED, CONTRADICTED, &verify_span()).is_ok());
}

#[derive(Default)]
struct VerifyTally {
    supported: usize,
    /// Contradicted, and the correction passed `check`: the tier would write it.
    corrected: usize,
    /// Contradicted, but `check` refused the correction.
    refused: usize,
    /// No verdict: unparseable, truncated or over the context.
    unparsed: usize,
}

impl VerifyTally {
    /// Why this case fails the run, if it does. A reply with no verdict
    /// fails it, as in `judge_golden_cases`: otherwise a model whose every
    /// reply is truncated, or `VERIFY_REPEATS=0`, passes with nothing measured.
    fn failure(&self, label: &str, contradicted: bool) -> Option<String> {
        let judged = self.supported + self.corrected + self.refused;
        if self.unparsed > 0 || judged == 0 {
            Some(format!(
                "{label}: {} of {} replies gave no verdict",
                self.unparsed,
                judged + self.unparsed
            ))
        } else if !contradicted && self.corrected > 0 {
            Some(format!("{label}: corrected {}/{judged}", self.corrected))
        } else {
            None
        }
    }
}

#[test]
fn a_verify_case_fails_on_a_lost_verdict_or_a_wrong_correction() {
    let tally = |supported, corrected, unparsed| VerifyTally {
        supported,
        corrected,
        unparsed,
        refused: 0,
    };
    // All truncated, one lost, and VERIFY_REPEATS=0.
    assert!(tally(0, 0, 5).failure("supported", false).is_some());
    assert!(tally(4, 0, 1).failure("supported", false).is_some());
    assert!(tally(0, 0, 0).failure("contradicted", true).is_some());
    assert!(tally(4, 1, 0).failure("unmentioned", false).is_some());
    assert!(tally(5, 0, 0).failure("supported", false).is_none());
    assert!(tally(1, 4, 0).failure("contradicted", true).is_none());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with a router; judges golden verify cases"]
async fn verify_golden_cases() {
    let model = std::env::var("JUDGE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
    let repeats: usize = std::env::var("VERIFY_REPEATS")
        .map_or(5, |n| n.parse().expect("VERIFY_REPEATS is a count"));
    let url = std::env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    // Its own worker name: the two live tests run in parallel in one namespace.
    let iii = iii_sdk::register_worker(&url, worker_named("judge-golden-verify"));
    let lines = verify_span();

    let mut wrong: Vec<String> = Vec::new();
    let mut report = String::new();
    for (label, note, contradicted) in VERIFY_CASES {
        let mut t = VerifyTally::default();
        let mut fixes: BTreeSet<String> = BTreeSet::new();
        for _ in 0..repeats {
            // The tier's own call path (model resolution included).
            let result = iii
                .complete(
                    &model,
                    VERIFY_SYSTEM,
                    prompt(note, &lines),
                    MAX_OUTPUT_TOKENS,
                )
                .await;
            let text = match classify(&result) {
                Outcome::Reply(text) => text,
                Outcome::InputShaped(_) => {
                    t.unparsed += 1;
                    continue;
                }
                Outcome::Transport(e) => panic!("{label}: {e}"),
            };
            match parse_verdict(&text) {
                Ok(Verdict::Supported) => t.supported += 1,
                Ok(Verdict::Contradicted { quote, corrected }) => {
                    match check(&quote, &corrected, note, &lines) {
                        Ok((fixed, _)) => {
                            t.corrected += 1;
                            fixes.insert(format!("written: {fixed}"));
                        }
                        Err(why) => {
                            t.refused += 1;
                            fixes.insert(format!("refused ({why}): {corrected}"));
                        }
                    }
                }
                Err(_) => t.unparsed += 1,
            }
        }
        report.push_str(&format!(
            "{label:<12} corrected {}/{repeats} supported {} refused {} unparsed {}\n",
            t.corrected, t.supported, t.refused, t.unparsed
        ));
        for f in &fixes {
            report.push_str(&format!("    {f}\n"));
        }
        wrong.extend(t.failure(label, contradicted));
    }
    println!("model {model}\n{report}");

    assert!(wrong.is_empty(), "verify golden failed: {wrong:?}");
}

/// Init options for a live test's worker under `name`.
fn worker_named(name: &str) -> iii_sdk::InitOptions {
    iii_sdk::InitOptions {
        metadata: Some(iii_sdk::iii::WorkerMetadata {
            name: name.into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}
