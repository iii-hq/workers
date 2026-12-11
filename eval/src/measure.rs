//! Deterministic per-case measurement from `results.json` + `transcript.json`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::*;

/// Rough tokens per character, used only to rank opportunities.
pub const TOK_PER_CHAR: f64 = 0.27;
pub const FIRST_STEP_THRESHOLD: u64 = 2000;

/// One occurrence of a pattern in one case. `count` feeds the opportunity's
/// metric (errors, chars, ...), `weight` its estimated impact in tokens (or
/// points for criteria).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Hit {
    pub kind: Kind,
    pub key: String,
    /// The function involved (call errors, repeats); empty otherwise.
    #[serde(default)]
    pub func: String,
    /// The full failure signature (call errors) or what changed (prefix: system, tools, both).
    #[serde(default)]
    pub sig: String,
    pub entry_id: Option<String>,
    pub excerpt: String,
    pub count: f64,
    pub weight: f64,
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max - 1).collect();
    t.push('…');
    t
}

fn text_of(content: &Value) -> String {
    content
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Ids and numbers become `#` so the same failure groups together.
fn normalize(s: &str) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.chars().any(|c| c.is_ascii_digit()) {
            if run.len() >= 8 {
                out.push('#');
            } else {
                let mut digits = false;
                for c in run.chars() {
                    if c.is_ascii_digit() {
                        if !digits {
                            out.push('#');
                        }
                        digits = true;
                    } else {
                        digits = false;
                        out.push(c);
                    }
                }
            }
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in flat.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The failure without its function name, so one refusal groups across functions.
pub fn error_signature(text: &str, func: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        for code in [&v["code"], &v["error"]["code"], &v["error_code"]] {
            if let Some(c) = code.as_str().filter(|c| !c.is_empty()) {
                return c.to_string();
            }
        }
    }
    let bare = text.replace(func, "");
    let norm = normalize(&bare);
    norm.trim_start_matches(|c: char| c.is_whitespace() || ":-·".contains(c))
        .chars()
        .take(80)
        .collect()
}

/// An E2E fixture function: no worker prefix, a hashed name, or the `e2etest` worker.
pub fn is_fixture(func: &str) -> bool {
    match func.split_once("::") {
        None => true,
        Some((worker, _)) => {
            worker.starts_with("e2e") || crate::opportunities::short_id(func) != func
        }
    }
}

/// "<worker> · <class>": the worker prefix (or "e2e fixture") and the first two
/// ": "-separated segments of the signature, without a trailing parenthetical.
pub fn error_group(func: &str, sig: &str) -> String {
    let worker = if is_fixture(func) {
        "e2e fixture"
    } else {
        func.split("::").next().unwrap_or(func)
    };
    let class: String = sig.split(": ").take(2).collect::<Vec<_>>().join(": ");
    let class = match class.rfind('(') {
        Some(i)
            if class[i..].matches(')').count() == 0
                || class.ends_with(')') && class[i..].matches(')').count() == 1 =>
        {
            class[..i].trim_end().to_string()
        }
        _ => class,
    };
    format!("{worker} · {}", class.trim())
}

fn only_unchanged(text: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let unchanged = |x: &Value| x["contract_status"] == "unchanged_in_context";
    match v["functions"].as_array() {
        Some(list) => !list.is_empty() && list.iter().all(unchanged),
        None => unchanged(&v),
    }
}

fn notice_key(data: &Value, text: &str) -> String {
    let kind = data["kind"].as_str().unwrap_or("notice");
    let hook = data["hook"]
        .as_str()
        .or_else(|| data["name"].as_str())
        .map(str::to_string)
        .or_else(|| {
            let t = text.trim_start().strip_prefix('<')?;
            let name: String = t
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            (!name.is_empty()).then_some(name)
        });
    match hook {
        Some(h) => format!("{kind}:{h}"),
        None => kind.to_string(),
    }
}

struct Call {
    func: String,
    step_tokens: u64,
    entry: Option<String>,
    canon: String,
}

pub fn measure(
    results: &Value,
    transcript: &Value,
    gh_run_id: u64,
    artifact: &str,
    repetition: Option<u64>,
) -> (Case, Vec<Hit>) {
    let scenario = results["scenarios"][0]["scenario_id"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let empty = vec![];
    let entries = transcript["messages"].as_array().unwrap_or(&empty);

    let mut m = Metrics::default();
    let mut hits: Vec<Hit> = vec![];
    let mut calls: HashMap<String, Call> = HashMap::new();
    // A repeat is the same call (function + canonical payload) that also got the same result.
    let mut last_call: HashMap<String, String> = HashMap::new();
    let mut dup_of: HashMap<String, String> = HashMap::new();
    let mut result_text: HashMap<String, String> = HashMap::new();
    let mut inputs: Vec<u64> = vec![];
    let mut prefix_hits: Vec<(usize, usize)> = vec![]; // (hit index, step index)
    let mut notice_hits: Vec<(usize, u64)> = vec![]; // (hit index, steps before)
    let mut prev_prefix: Option<(String, String)> = None;
    // a compaction rewrites the prompt by design: the next prefix change is not waste
    let mut compacted = false;
    let (mut cost, mut cost_known) = (0.0, true);
    let mut harness_build: Option<String> = None;
    let mut first_entry: Option<String> = None;

    for e in entries {
        let id = e["entry_id"].as_str().map(str::to_string);
        if e["custom"]["custom_type"] == "compaction" {
            compacted = true;
            continue;
        }
        if let Some(c) = e["custom"]
            .as_object()
            .filter(|c| c["custom_type"] == "model_notice")
        {
            let data = &c["data"];
            let text = data["text"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| text_of(&data["message"]["content"]));
            let chars = text.chars().count() as u64;
            let key = notice_key(data, &text);
            // the whole notice, so whoever shortens it sees what it says
            m.notices += 1;
            m.notice_chars += chars;
            *m.notice_chars_by_kind.entry(key.clone()).or_default() += chars;
            notice_hits.push((hits.len(), m.steps));
            hits.push(Hit {
                kind: Kind::NoticeWeight,
                func: String::new(),
                sig: String::new(),
                key,
                entry_id: id,
                excerpt: truncate(&text, 4000),
                count: chars as f64,
                weight: chars as f64 * TOK_PER_CHAR,
            });
            continue;
        }
        let msg = &e["message"];
        match msg["role"].as_str() {
            Some("assistant") => {
                let mut step_tokens = 0;
                if msg["usage"].is_object() {
                    let u = |k: &str| msg["usage"][k].as_f64().unwrap_or(0.0).max(0.0) as u64;
                    let (input, output) = (u("input"), u("output"));
                    step_tokens = input + output;
                    m.input_uncached += input;
                    m.output += output;
                    m.cache_read += u("cache_read");
                    m.reasoning += u("reasoning");
                    match msg["usage"]["cost_usd"].as_f64() {
                        Some(c) => cost += c,
                        None => cost_known = false,
                    }
                    if m.steps == 0 {
                        m.first_step_uncached = input;
                        first_entry = id.clone();
                    }
                    if harness_build.is_none() {
                        harness_build = e["origin"]["build"].as_str().map(str::to_string);
                    }
                    let req = &e["origin"]["req"];
                    if let (Some(s), Some(t)) =
                        (req["system_sha"].as_str(), req["tools_sha"].as_str())
                    {
                        let now = (s.to_string(), t.to_string());
                        if let Some(p) = prev_prefix.as_ref().filter(|p| **p != now && !compacted) {
                            let what = match (p.0 != now.0, p.1 != now.1) {
                                (true, true) => "system prompt and tools",
                                (true, false) => "system prompt",
                                _ => "tools",
                            };
                            prefix_hits.push((hits.len(), m.steps as usize));
                            m.prefix_changes += 1;
                            hits.push(Hit {
                                kind: Kind::PrefixChange,
                                func: String::new(),
                                sig: match what {
                                    "system prompt and tools" => "both",
                                    "system prompt" => "system",
                                    _ => "tools",
                                }
                                .to_string(),
                                key: String::new(),
                                entry_id: id.clone(),
                                excerpt: format!(
                                    "the {what} changed at step {} (sha {} → {})",
                                    m.steps + 1,
                                    short12(if what == "tools" { &p.1 } else { &p.0 }),
                                    short12(if what == "tools" { &now.1 } else { &now.0 }),
                                ),
                                count: 1.0,
                                weight: 0.0,
                            });
                        }
                        prev_prefix = Some(now);
                        compacted = false;
                    }
                    inputs.push(input);
                    m.steps += 1;
                }
                for block in msg["content"].as_array().unwrap_or(&empty) {
                    if block["type"] != "function_call" {
                        continue;
                    }
                    let fid = block["function_id"].as_str().unwrap_or("");
                    let args = &block["arguments"];
                    let (func, payload) = if fid == "agent_call" {
                        (
                            args["function"]
                                .as_str()
                                .unwrap_or("agent_call")
                                .to_string(),
                            &args["payload"],
                        )
                    } else {
                        (fid.to_string(), args)
                    };
                    m.calls += 1;
                    m.by_function.entry(func.clone()).or_default().calls += 1;
                    let canon = payload.to_string(); // serde_json maps are sorted: canonical
                    if let Some(call_id) = block["id"].as_str()
                        && let Some(prev) =
                            last_call.insert(format!("{func}\0{canon}"), call_id.to_string())
                    {
                        dup_of.insert(call_id.to_string(), prev);
                    }
                    if let Some(call_id) = block["id"].as_str() {
                        calls.insert(
                            call_id.to_string(),
                            Call {
                                func,
                                step_tokens,
                                entry: id.clone(),
                                canon,
                            },
                        );
                    }
                }
            }
            Some("function_result") => {
                let call_id = msg["function_call_id"].as_str().unwrap_or("");
                let func = calls
                    .get(call_id)
                    .map(|c| c.func.clone())
                    .unwrap_or_else(|| {
                        msg["function_id"].as_str().unwrap_or("unknown").to_string()
                    });
                let text = text_of(&msg["content"]);
                let chars = text.chars().count() as u64;
                m.result_chars += chars;
                m.by_function.entry(func.clone()).or_default().result_chars += chars;
                if let Some(prev) = dup_of.get(call_id)
                    && result_text.get(prev) == Some(&text)
                    && let Some(call) = calls.get(call_id)
                {
                    m.repeated_calls += 1;
                    m.by_function.entry(func.clone()).or_default().repeats += 1;
                    hits.push(Hit {
                        kind: Kind::RepeatedCall,
                        func: func.clone(),
                        sig: String::new(),
                        key: func.clone(),
                        entry_id: call.entry.clone(),
                        excerpt: truncate(&format!("{func} {}", call.canon), 400),
                        count: 1.0,
                        weight: chars as f64 * TOK_PER_CHAR,
                    });
                }
                result_text.insert(call_id.to_string(), text.clone());
                if msg["is_error"] == true {
                    m.call_errors += 1;
                    m.by_function.entry(func.clone()).or_default().errors += 1;
                    let sig = error_signature(&text, &func);
                    *m.errors_by_signature
                        .entry(format!("{func} · {sig}"))
                        .or_default() += 1;
                    let weight = calls.get(call_id).map_or(0, |c| c.step_tokens) as f64;
                    hits.push(Hit {
                        kind: Kind::CallError,
                        func: func.clone(),
                        key: error_group(&func, &sig),
                        sig,
                        entry_id: id,
                        excerpt: truncate(&format!("{func}: {text}"), 400),
                        count: 1.0,
                        weight,
                    });
                } else if func == "engine::functions::info" && only_unchanged(&text) {
                    m.rediscoveries += 1;
                    hits.push(Hit {
                        kind: Kind::Rediscovery,
                        func: String::new(),
                        sig: String::new(),
                        key: String::new(),
                        entry_id: id,
                        excerpt: truncate(&text, 400),
                        count: 1.0,
                        weight: chars as f64 * TOK_PER_CHAR,
                    });
                }
            }
            _ => {}
        }
    }

    for (i, before) in notice_hits {
        hits[i].weight *= m.steps.saturating_sub(before) as f64;
    }
    for (i, step) in prefix_hits {
        hits[i].weight = inputs[step..].iter().sum::<u64>() as f64;
    }
    m.tokens = m.input_uncached + m.output;
    m.cost_usd = cost_known.then_some(cost);
    if m.first_step_uncached > FIRST_STEP_THRESHOLD {
        hits.push(Hit {
            kind: Kind::FirstStepMiss,
            func: String::new(),
            sig: String::new(),
            key: String::new(),
            entry_id: first_entry,
            excerpt: format!(
                "first step sent {} uncached input tokens",
                m.first_step_uncached
            ),
            count: m.first_step_uncached as f64,
            weight: m.first_step_uncached as f64,
        });
    }

    let criteria: Vec<Criterion> = results["assessment_contract"]["runs"][0]["assessments"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .map(|a| Criterion {
            id: a["criterion_id"].as_str().unwrap_or("").to_string(),
            outcome: a["outcome"].as_str().unwrap_or("").to_string(),
            awarded: a["score"]["awarded"].as_f64().unwrap_or(0.0),
            possible: a["score"]["possible"].as_f64().unwrap_or(0.0),
            summary: a["summary"].as_str().unwrap_or("").to_string(),
        })
        .collect();
    for c in criteria.iter().filter(|c| c.outcome == "failed") {
        hits.push(Hit {
            kind: Kind::CriterionFailure,
            func: String::new(),
            sig: String::new(),
            key: format!("{scenario} · {}", c.id),
            entry_id: None,
            excerpt: truncate(&c.summary, 400),
            count: 1.0,
            weight: c.possible - c.awarded,
        });
    }
    let score = Score {
        awarded: criteria.iter().map(|c| c.awarded).sum(),
        possible: criteria.iter().map(|c| c.possible).sum(),
    };
    let opt = |v: &Value| v.as_str().map(str::to_string);
    let case = Case {
        key: format!("{gh_run_id}/{artifact}"),
        gh_run_id,
        artifact: artifact.to_string(),
        scenario_id: scenario,
        repetition,
        model: results["subject"]["model"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        provider: results["subject"]["provider"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        harness_build,
        passed: results["passed"].as_bool().unwrap_or(false),
        score,
        criteria,
        metrics: m,
        started_at: opt(&results["execution"]["started_at"]),
        completed_at: opt(&results["execution"]["completed_at"]),
    };
    (case, hits)
}

pub fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn short12(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (Value, Value) {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/case-shell");
        let read = |p: &str| {
            serde_json::from_slice(&std::fs::read(format!("{dir}/{p}")).unwrap()).unwrap()
        };
        (read("results.json"), read("transcript.json"))
    }

    #[test]
    fn exact_numbers_on_the_real_case() {
        let (r, t) = fixture();
        let (c, hits) = measure(
            &r,
            &t,
            48439006648,
            "e2e-observation-48439006648-pr-r01-case-shell-coder-sandbox-gh-1",
            Some(1),
        );
        let m = &c.metrics;
        assert_eq!(
            c.key,
            "48439006648/e2e-observation-48439006648-pr-r01-case-shell-coder-sandbox-gh-1"
        );
        assert_eq!(c.scenario_id, "shell_coder_sandbox");
        assert_eq!(
            (c.model.as_str(), c.provider.as_str()),
            ("deepseek-flash", "deepseek")
        );
        assert!(c.passed);
        assert_eq!(
            c.harness_build.as_deref(),
            Some("ab06ab35a27c60771cb20311d77a91800819a120")
        );
        assert_eq!(c.started_at.as_deref(), Some("2026-12-10T00:23:55.992Z"));
        // Values below were computed independently with python3 over the same file.
        assert_eq!(
            (
                m.steps,
                m.calls,
                m.call_errors,
                m.repeated_calls,
                m.rediscoveries
            ),
            (9, 14, 0, 0, 0)
        ); // shell::exec reruns the tests after the fix but gets another result: not a repeat
        assert_eq!(
            (m.input_uncached, m.output, m.cache_read, m.reasoning),
            (9204, 7976, 306_432, 2892)
        );
        assert_eq!(m.tokens, 9204 + 7976);
        assert_eq!(m.first_step_uncached, 2010);
        assert_eq!(m.prefix_changes, 0);
        assert!((m.cost_usd.unwrap() - 0.014170992).abs() < 1e-9);
        assert_eq!((m.notices, m.notice_chars), (1, 690));
        assert_eq!(
            m.notice_chars_by_kind.get("hook:mention_providers"),
            Some(&690)
        );
        assert_eq!(m.result_chars, 20_467);
        assert_eq!(m.by_function["shell::exec"].calls, 6);
        assert_eq!(
            c.score,
            Score {
                awarded: 95.0,
                possible: 100.0
            }
        );
        assert_eq!(c.criteria[0].id, "worker_setup");
        let kinds: Vec<Kind> = hits.iter().map(|h| h.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::NoticeWeight,
                Kind::FirstStepMiss,
                Kind::CriterionFailure
            ]
        );
        assert_eq!(m.by_function["shell::exec"].repeats, 0);
        assert_eq!(hits[2].key, "shell_coder_sandbox · scope_and_lifecycle");
        assert_eq!(
            hits[0].weight,
            690.0 * TOK_PER_CHAR * 9.0,
            "the notice sat before all 9 steps"
        );
    }

    #[test]
    fn a_prefix_change_after_a_compaction_is_by_design() {
        let step = |eid: &str, sys: &str| json!({"entry_id":eid,"message":{"role":"assistant","content":[],"usage":{"input":100,"output":10}},"origin":{"req":{"system_sha":sys,"tools_sha":"t"}}});
        let t = json!({"messages":[
            step("a1","s1"),
            {"entry_id":"k1","custom":{"custom_type":"compaction","data":{}}},
            step("a2","s2"),
            step("a3","s3"),
        ]});
        let r = json!({"scenarios":[{"scenario_id":"sc"}],"passed":true});
        let (c, hits) = measure(&r, &t, 1, "a", None);
        assert_eq!(c.metrics.prefix_changes, 1, "only s2 → s3 counts");
        let h = hits.iter().find(|h| h.kind == Kind::PrefixChange).unwrap();
        assert_eq!(h.entry_id.as_deref(), Some("a3"));
    }

    #[test]
    fn errors_repeats_prefix_and_rediscovery_on_a_synthetic_transcript() {
        let call = |id: &str, func: &str, payload: Value| json!({"type":"function_call","id":id,"function_id":"agent_call","arguments":{"function":func,"payload":payload}});
        let step = |eid: &str, sys: &str, input: u64, calls: Vec<Value>| json!({"entry_id":eid,"message":{"role":"assistant","content":calls,"usage":{"input":input,"output":10,"cache_read":0,"reasoning":0,"cost_usd":0.5}},"origin":{"build":"b1","req":{"system_sha":sys,"tools_sha":"t"}}});
        let result = |eid: &str, cid: &str, func: &str, err: bool, text: &str| json!({"entry_id":eid,"message":{"role":"function_result","function_call_id":cid,"function_id":func,"is_error":err,"content":[{"type":"text","text":text}]}});
        let t = json!({"messages":[
            step("a1","s1",100,vec![call("c1","coder::edit",json!({"p":1,"q":2})),call("c2","engine::functions::info",json!({"id":"x"}))]),
            result("r1","c1","coder::edit",true,"invalid_args: field 42 missing in call_8f3a9b1c77"),
            result("r2","c2","engine::functions::info",false,"{\"functions\":[{\"function_id\":\"x\",\"contract_status\":\"unchanged_in_context\"}]}"),
            step("a2","s2",300,vec![call("c3","coder::edit",json!({"q":2,"p":1}))]),
            result("r3","c3","coder::edit",true,"invalid_args: field 42 missing in call_8f3a9b1c77"),
        ]});
        let r = json!({"scenarios":[{"scenario_id":"sc"}],"passed":false});
        let (c, hits) = measure(&r, &t, 1, "a", None);
        let m = c.metrics;
        assert_eq!(
            (
                m.steps,
                m.calls,
                m.call_errors,
                m.repeated_calls,
                m.rediscoveries,
                m.prefix_changes
            ),
            (2, 3, 2, 1, 1, 1)
        );
        assert_eq!(
            m.errors_by_signature.len(),
            1,
            "ids and numbers collapse: {:?}",
            m.errors_by_signature
        );
        assert_eq!(
            m.errors_by_signature["coder::edit · invalid_args: field # missing in #"],
            2
        );
        assert_eq!(m.by_function["coder::edit"].repeats, 1);
        assert_eq!(m.cost_usd, Some(1.0));
        let prefix = hits.iter().find(|h| h.kind == Kind::PrefixChange).unwrap();
        assert_eq!(
            prefix.weight, 300.0,
            "input of the steps from the change on"
        );
        let rep = hits.iter().find(|h| h.kind == Kind::RepeatedCall).unwrap();
        assert!(
            (rep.weight
                - "invalid_args: field 42 missing in call_8f3a9b1c77".len() as f64 * TOK_PER_CHAR)
                .abs()
                < 1e-9
        );
        let err = hits.iter().find(|h| h.kind == Kind::CallError).unwrap();
        assert_eq!(err.weight, 110.0, "tokens of the step that made the call");
    }

    #[test]
    fn errors_group_by_worker_and_class() {
        let g = |f: &str, sig: &str| error_group(f, sig);
        assert_eq!(
            g(
                "coder::update-file",
                "remote error (invocation_failed): serialization error: missing field `x` at line 1"
            ),
            "coder · remote error (invocation_failed): serialization error"
        );
        assert_eq!(
            g(
                "coder::create-file",
                "did not run: its arguments are not valid JSON (expected ',' or '}' in an object, "
            ),
            "coder · did not run: its arguments are not valid JSON"
        );
        assert_eq!(
            g("shell::exec", "invocation timed out"),
            "shell · invocation timed out"
        );
        assert_eq!(
            g("kanban_eval_321539da590794a6ab80::exec", "boom: x"),
            "e2e fixture · boom: x"
        );
        assert_eq!(
            g("e2etest::number_archive_447f06df", "nope"),
            "e2e fixture · nope"
        );
        assert!(is_fixture("plain") && !is_fixture("fp::batch"));
    }

    #[test]
    fn unknown_cost_is_null_and_explicit_codes_win() {
        let t = json!({"messages":[
            {"entry_id":"a","message":{"role":"assistant","content":[],"usage":{"input":1,"output":1}}}
        ]});
        let (c, _) = measure(&json!({}), &t, 1, "a", None);
        assert_eq!(c.metrics.cost_usd, None);
        assert_eq!(
            error_signature(r#"{"error":{"code":"E_BAD","message":"x 12"}}"#, "f"),
            "E_BAD"
        );
        assert_eq!(
            error_signature("coder::edit did not run: args 12", "coder::edit"),
            error_signature(
                "coder::create-file: did not run: args 7",
                "coder::create-file"
            ),
            "the same refusal groups across functions"
        );
        assert_eq!(truncate(&"x".repeat(500), 400).chars().count(), 400);
    }
}
