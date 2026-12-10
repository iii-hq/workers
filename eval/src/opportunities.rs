//! Opportunities: patterns that repeat across baseline cases, ranked by an
//! estimated impact. Recomputed on demand from the stored cases.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::measure::Hit;
use crate::store::{CaseRec, RunFile, iso};
use crate::types::*;

#[derive(Serialize)]
pub struct Computed {
    pub window: Window,
    pub opportunities: Vec<Opportunity>,
}

/// E2E fixtures name their functions with long hashes
/// (`kanban_eval_3215…::exec`); keep 8 characters of any run of 16+
/// alphanumerics that contains a digit.
pub fn short_id(name: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 16 && run.chars().any(|c| c.is_ascii_digit()) {
            out.push_str(&run[..8]);
            out.push('…');
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

#[test]
fn short_id_cuts_fixture_hashes_only() {
    assert_eq!(
        short_id("kanban_eval_321539da590794a6ab80::exec"),
        "kanban_eval_321539da…::exec"
    );
    assert_eq!(short_id("coder::create-file"), "coder::create-file");
    assert_eq!(
        short_id("e2etest::number_archive_447f06df"),
        "e2etest::number_archive_447f06df"
    );
}

pub fn kind_str(kind: Kind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn opportunity_id(kind: Kind, key: &str) -> String {
    let digest = Sha256::digest(format!("{}\0{key}", kind_str(kind)).as_bytes());
    format!(
        "op_{}",
        digest
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

fn group_of(kind: Kind) -> Group {
    match kind {
        Kind::CallError => Group::Reliability,
        Kind::CriterionFailure => Group::Quality,
        _ => Group::Efficiency,
    }
}

/// The per-case value a fix on this opportunity must lower; `None` when the
/// case is not one the metric applies to (another scenario).
/// Whether a case's hit belongs to the opportunity `(kind, key)`. Criteria
/// group across scenarios (hits say "scenario · criterion", the key is the
/// criterion); call-error opportunities from before the worker grouping were
/// keyed by the raw signature.
/// How `Impact.value` is estimated, for the page: the proof measures the
/// metric itself (characters, errors...), not this.
fn impact_note(kind: Kind) -> &'static str {
    match kind {
        Kind::NoticeWeight => {
            "the notice's characters × 0.27 tokens per character × the later steps that re-send it; the proof measures the characters"
        }
        Kind::PrefixChange => {
            "the input tokens of every step after the change, which can no longer read the cache"
        }
        Kind::RepeatedCall | Kind::Rediscovery => {
            "the repeated result's characters × 0.27 tokens per character"
        }
        Kind::CallError => "the tokens of the step that made the failed call, which is redone",
        Kind::FirstStepMiss => "the first step's input tokens that missed the cache",
        Kind::CriterionFailure => "the points the failed check costs, out of the case's score",
    }
}

pub fn hit_matches(kind: Kind, key: &str, h: &Hit) -> bool {
    h.kind == kind
        && (h.key == key
            || (kind == Kind::CriterionFailure
                && h.key.split_once(" · ").is_some_and(|(_, c)| c == key))
            || (kind == Kind::CallError && h.sig == key))
}

pub fn case_metric(opp: Option<(Kind, &str)>, case: &Case) -> Option<f64> {
    let m = &case.metrics;
    let Some((kind, key)) = opp else {
        return Some(m.tokens as f64);
    };
    Some(match kind {
        Kind::CallError => {
            m.errors_by_signature
                .iter()
                .filter(|(k, _)| {
                    k.split_once(" · ").is_some_and(|(func, sig)| {
                        sig == key || crate::measure::error_group(func, sig) == key
                    })
                })
                .map(|(_, n)| *n as f64)
                .sum::<f64>()
                + 0.0
        } // an empty f64 sum is -0.0
        Kind::RepeatedCall => m.by_function.get(key).map_or(0, |f| f.repeats) as f64,
        Kind::Rediscovery => m.rediscoveries as f64,
        Kind::NoticeWeight => *m.notice_chars_by_kind.get(key).unwrap_or(&0) as f64,
        Kind::PrefixChange => m.prefix_changes as f64,
        Kind::FirstStepMiss => m.first_step_uncached as f64,
        Kind::CriterionFailure => {
            // "scenario · criterion" (older proofs) or the criterion alone
            let (scenario, criterion) = key.split_once(" · ").unwrap_or(("", key));
            (scenario.is_empty() || case.scenario_id == scenario).then_some(())?;
            let c = case.criteria.iter().find(|c| c.id == criterion)?;
            f64::from(c.outcome == "failed")
        }
    })
}

fn scope(affected: u64, total: u64, scenarios: &[String]) -> String {
    match scenarios {
        [one] => format!("in {affected} of {total} {one} cases"),
        many => format!("in {affected} of {total} cases of {} scenarios", many.len()),
    }
}

struct Facts<'a> {
    kind: Kind,
    key: &'a str,
    funcs: Vec<String>,
    per_case: f64,
    affected: u64,
    total: u64,
    occurrences: usize,
    scenarios: &'a [String],
    /// distinct full signatures (call errors) or prefix change kinds, most frequent first
    sigs: Vec<(String, usize)>,
}

fn describe(f: &Facts) -> (String, String) {
    let sc = scope(f.affected, f.total, f.scenarios);
    let seen = format!(
        "Seen {} times {sc} ({:.0}% of them).",
        f.occurrences,
        f.affected as f64 / f.total.max(1) as f64 * 100.0
    );
    let key = f.key;
    match f.kind {
        Kind::CallError => {
            let (worker, class) = key.split_once(" · ").unwrap_or(("", key));
            let who = if worker == "e2e fixture" {
                "E2E fixture functions fail".to_string()
            } else {
                format!("`{worker}` calls fail")
            };
            let mut names: Vec<String> = f.funcs.iter().map(|n| short_id(n)).collect();
            let more = names.len().saturating_sub(8);
            names.truncate(8);
            let funcs = if more > 0 {
                format!("{} and {more} more", names.join(", "))
            } else {
                names.join(", ")
            };
            let sigs: Vec<String> = f
                .sigs
                .iter()
                .take(5)
                .map(|(s, n)| format!("«{s}» ×{n}"))
                .collect();
            let rest = f.sigs.len().saturating_sub(5);
            (
                format!("{who} with «{class}» {sc}"),
                format!(
                    "{seen} Functions: {funcs}. {} distinct signature(s): {}{}. Each error costs a model step and usually a retry ({:.2} errors per case).",
                    f.sigs.len(),
                    sigs.join("; "),
                    if rest > 0 {
                        format!("; and {rest} more")
                    } else {
                        String::new()
                    },
                    f.per_case
                ),
            )
        }
        Kind::RepeatedCall => (
            format!(
                "`{key}` is called again with identical arguments and gets the same result {sc}"
            ),
            format!(
                "{seen} The repeated result goes back into the context for nothing ({:.2} repeats per case).",
                f.per_case
            ),
        ),
        Kind::Rediscovery => (
            format!(
                "Contracts already in context are fetched again with engine::functions::info {sc}"
            ),
            format!(
                "{seen} The call only returned `unchanged_in_context` markers ({:.2} per case).",
                f.per_case
            ),
        ),
        Kind::NoticeWeight => (
            format!("The `{key}` notice is added to the context {sc}"),
            format!(
                "{seen} About {:.0} characters of notice per case, carried by every following step.",
                f.per_case
            ),
        ),
        Kind::PrefixChange => (
            format!("The cached prefix (system prompt or tools) changes mid-session {sc}"),
            {
                let n = |k: &str| f.sigs.iter().find(|(s, _)| s == k).map_or(0, |(_, n)| *n);
                format!(
                    "{seen} Of the changes, the system prompt changed {} times, the tools {} times, both {} times. Each change invalidates the cache and resends the history as new input ({:.2} changes per case).",
                    n("system"),
                    n("tools"),
                    n("both"),
                    f.per_case
                )
            },
        ),
        Kind::FirstStepMiss => (
            format!(
                "The first step sends {:.0} uncached input tokens on average {sc}",
                f.per_case
            ),
            format!(
                "{seen} Scenarios: {}. The first step of these cases starts without a warm cache.",
                f.scenarios.join(", ")
            ),
        ),
        Kind::CriterionFailure => {
            let criterion = key.split_once(" · ").map_or(key, |(_, c)| c);
            (
                format!(
                    "Criterion `{criterion}` fails {sc} ({:.0}%)",
                    f.per_case * 100.0
                ),
                format!(
                    "{seen} The E2E scores it in {} and the scenario loses its points each time.",
                    f.scenarios.join(", ")
                ),
            )
        }
    }
}

type HitRef<'a> = (&'a RunFile, &'a CaseRec, &'a Hit);

/// Up to 10 evidences, one per case first, heaviest first.
fn pick_evidence(hits: &[HitRef], e2e_repo: &str) -> Vec<Evidence> {
    let mut order: Vec<usize> = (0..hits.len()).collect();
    order.sort_by(|a, b| hits[*b].2.weight.total_cmp(&hits[*a].2.weight));
    // first the heaviest of each distinct signature, then one per case, then the rest
    let (mut sigs, mut cases) = (BTreeSet::new(), BTreeSet::new());
    let (mut first, mut second, mut rest) = (vec![], vec![], vec![]);
    for i in order {
        let new_sig = sigs.insert(&hits[i].2.sig);
        let new_case = cases.insert(&hits[i].1.case.key);
        if new_sig && !hits[i].2.sig.is_empty() {
            first.push(i);
        } else if new_case {
            second.push(i);
        } else {
            rest.push(i);
        }
    }
    first
        .into_iter()
        .chain(second)
        .chain(rest)
        .take(10)
        .map(|i| {
            let (rf, rec, hit) = hits[i];
            Evidence {
                case_key: rec.case.key.clone(),
                gh_run_id: rf.run.gh_run_id,
                run_url: format!(
                    "https://github.com/{e2e_repo}/actions/runs/{}",
                    rf.run.gh_run_id
                ),
                scenario_id: rec.case.scenario_id.clone(),
                entry_id: hit.entry_id.clone(),
                excerpt: hit.excerpt.clone(),
            }
        })
        .collect()
}

/// A plain sentence on why an opportunity may not be a Harness problem worth fixing.
fn caveat(
    kind: Kind,
    per_case: f64,
    affected: u64,
    total: u64,
    funcs: &[String],
    sigs: &[(String, usize)],
    scenarios: &[String],
) -> Option<String> {
    let share = affected as f64 / total.max(1) as f64;
    let say = |t: &str| Some(t.to_string());
    if kind == Kind::CriterionFailure && per_case >= 0.95 {
        return say(
            "Fails in almost every case of this scenario: likely a bar no model meets today or a scenario baseline, not a Harness regression.",
        );
    }
    if kind == Kind::CriterionFailure && scenarios.len() == 1 {
        return say(
            "A check of one scenario only: the failure may come from the model or that scenario's task, not the Harness. Read the evidence before fixing.",
        );
    }
    // a notice in every case is the best place to save: its size is the
    // Harness's to choose, so ubiquity doesn't fold it away
    if share >= 0.99 && kind != Kind::NoticeWeight {
        return say(
            "Present in nearly every case: this is how the Harness works today. Worth it only if it can be made smaller or moved into the cached prefix.",
        );
    }
    if kind == Kind::FirstStepMiss {
        return say(
            "A session's first step cannot read the cache; this pays off only if more of the first prompt becomes cacheable across sessions.",
        );
    }
    if kind == Kind::CallError {
        if !funcs.is_empty()
            && funcs.iter().all(|f| f.starts_with("fp::"))
            && sigs.iter().any(|(s, _)| s.contains("refused"))
        {
            return say(
                "These are refusals by design; check whether the model could have known before calling.",
            );
        }
        if scenarios.len() == 1
            || (!funcs.is_empty() && funcs.iter().all(|f| crate::measure::is_fixture(f)))
        {
            return say(
                "Seen in one scenario only: may come from that scenario's fixture or task, not the Harness.",
            );
        }
    }
    None
}

pub fn compute(
    cfg: &Config,
    runs: &BTreeMap<u64, RunFile>,
    dismissed: &BTreeMap<String, String>,
    fixes: &BTreeMap<String, FixRec>,
    now: i64,
) -> Computed {
    let cutoff = iso(now - cfg.ingest.days as i64 * 86_400);
    let window: Vec<&RunFile> = runs
        .values()
        .filter(|r| {
            r.run.source == RunSource::Ci
                && r.run.ingest_error.is_none()
                && r.run.created_at >= cutoff
        })
        .collect();
    let all: Vec<(&RunFile, &CaseRec)> = window
        .iter()
        .flat_map(|r| r.cases.iter().map(move |c| (*r, c)))
        .collect();
    // cases and summed first-step input per scenario: the denominators
    let mut per_scenario: BTreeMap<&str, (u64, f64)> = BTreeMap::new();
    let mut groups: BTreeMap<(Kind, String), Vec<HitRef>> = BTreeMap::new();
    for (rf, rec) in &all {
        let e = per_scenario.entry(&rec.case.scenario_id).or_default();
        e.0 += 1;
        e.1 += rec.case.metrics.first_step_uncached as f64;
        for hit in &rec.hits {
            // a criterion groups across scenarios: the same check failing in
            // five memory_precise_* scenarios is one problem, not five
            let key = match (hit.kind, hit.key.split_once(" · ")) {
                (Kind::CriterionFailure, Some((_, criterion))) => criterion.to_string(),
                _ => hit.key.clone(),
            };
            groups
                .entry((hit.kind, key))
                .or_default()
                .push((rf, rec, hit));
        }
    }

    let mut out = vec![];
    for ((kind, key), hits) in groups {
        let cases: BTreeSet<&String> = hits.iter().map(|h| &h.1.case.key).collect();
        let campaigns: BTreeSet<u64> = hits.iter().map(|h| h.0.run.gh_run_id).collect();
        let affected = cases.len() as u64;
        let scenarios: Vec<String> = hits
            .iter()
            .map(|h| h.1.case.scenario_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        // the denominator: cases of the scenarios where the pattern occurred
        let (total, first_sum) = scenarios.iter().fold((0u64, 0.0), |(t, f), s| {
            let (n, fs) = per_scenario.get(s.as_str()).copied().unwrap_or_default();
            (t + n, f + fs)
        });
        if total == 0 || affected < 3 || campaigns.len() < 2 {
            continue;
        }
        if kind == Kind::CriterionFailure && (affected as f64) < 0.3 * total as f64 {
            continue;
        }
        let n = total as f64;
        let per_case = match kind {
            Kind::FirstStepMiss => first_sum / n,
            Kind::CriterionFailure => affected as f64 / n,
            _ => hits.iter().map(|h| h.2.count).sum::<f64>() / n,
        };
        let id = opportunity_id(kind, &key);
        let funcs: Vec<String> = hits
            .iter()
            .map(|h| h.2.func.clone())
            .filter(|f| !f.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut sig_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for h in &hits {
            if !h.2.sig.is_empty() {
                *sig_counts.entry(&h.2.sig).or_default() += 1;
            }
        }
        let mut sigs: Vec<(String, usize)> = sig_counts
            .into_iter()
            .map(|(k, n)| (k.to_string(), n))
            .collect();
        sigs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let window_total = hits.iter().map(|h| h.2.weight).sum::<f64>();
        let cav =
            caveat(kind, per_case, affected, total, &funcs, &sigs, &scenarios).or_else(|| {
                (kind != Kind::CriterionFailure && window_total < 1000.0).then(|| {
                    "Under 1,000 tokens over the whole window: too small to be worth a fix."
                        .to_string()
                })
            });
        let (title, detail) = describe(&Facts {
            kind,
            key: &key,
            funcs,
            per_case,
            affected,
            total,
            occurrences: hits.len(),
            scenarios: &scenarios,
            sigs,
        });
        let (name, unit) = match kind {
            Kind::CallError => (format!("errors_by_signature[{key}]"), "errors/case"),
            Kind::RepeatedCall => (format!("by_function[{key}].repeats"), "repeats/case"),
            Kind::Rediscovery => ("rediscoveries".to_string(), "rediscoveries/case"),
            Kind::NoticeWeight => (format!("notice_chars_by_kind[{key}]"), "chars/case"),
            Kind::PrefixChange => ("prefix_changes".to_string(), "changes/case"),
            Kind::FirstStepMiss => ("first_step_uncached".to_string(), "tokens/case"),
            Kind::CriterionFailure => (format!("criterion_failure[{key}]"), "failure rate"),
        };
        let seen_at = |h: &HitRef| {
            h.1.case
                .started_at
                .clone()
                .unwrap_or_else(|| h.0.run.created_at.clone())
        };
        // by id, or by the same evidence: regrouping changes the id, not the
        // transcript entries (one entry is one call, so it belongs to one group)
        let entries: BTreeSet<(u64, &str)> = hits
            .iter()
            .filter_map(|h| Some((h.0.run.gh_run_id, h.2.entry_id.as_deref()?)))
            .collect();
        let same = |e: &Evidence| match &e.entry_id {
            Some(en) => entries.contains(&(e.gh_run_id, en.as_str())),
            None => cases.contains(&e.case_key),
        };
        let mine: Vec<&FixRec> = fixes
            .values()
            .filter(|f| {
                f.fix.opportunity_id.as_deref() == Some(&id)
                    || f.opp
                        .as_ref()
                        .is_some_and(|o| o.kind == kind && o.evidence.iter().any(same))
            })
            .collect();
        let dismissed_reason = dismissed.get(&id).cloned();
        let status = if dismissed_reason.is_some() {
            OppStatus::Dismissed
        } else if mine
            .iter()
            .any(|f| f.fix.status == FixStatus::Done && f.fix.verdict == Some(Verdict::Improved))
        {
            OppStatus::Fixed
        } else if mine.iter().any(|f| f.fix.status.is_active()) {
            OppStatus::Fixing
        } else {
            OppStatus::Open
        };
        out.push(Opportunity {
            id,
            kind,
            group: group_of(kind),
            key: key.to_string(),
            title,
            detail,
            metric: OppMetric {
                name,
                unit: unit.into(),
                per_case,
                cases_affected: affected,
                cases_total: total,
            },
            total: OppTotal {
                value: window_total,
                unit: if kind == Kind::CriterionFailure {
                    "points"
                } else {
                    "tokens"
                }
                .into(),
            },
            caveat: cav,
            impact: Impact {
                value: hits.iter().map(|h| h.2.weight).sum::<f64>() / n,
                unit: if kind == Kind::CriterionFailure {
                    "points/case"
                } else {
                    "tokens/case"
                }
                .into(),
                note: impact_note(kind).into(),
            },
            scenarios,
            evidence: pick_evidence(&hits, &cfg.e2e_repo),
            first_seen: hits.iter().map(seen_at).min().unwrap_or_default(),
            last_seen: hits.iter().map(seen_at).max().unwrap_or_default(),
            status,
            dismissed_reason,
            fix_ids: mine.iter().map(|f| f.fix.id.clone()).collect(),
            scenario_rates: vec![],
            targeted: None,
        });
    }
    // no caveat first; then reliability, efficiency, quality; biggest total first
    out.sort_by(|a, b| {
        let rank = |g: Group| match g {
            Group::Reliability => 0,
            Group::Efficiency => 1,
            Group::Quality => 2,
        };
        let key = |o: &Opportunity| (o.caveat.is_some(), rank(o.group));
        key(a)
            .cmp(&key(b))
            .then(b.total.value.total_cmp(&a.total.value))
            .then(a.id.cmp(&b.id))
    });
    Computed {
        window: Window {
            from: cutoff,
            to: iso(now),
            runs: window.len() as u64,
            cases: all.len() as u64,
        },
        opportunities: out,
    }
}

/// The opportunities of the stored window, now.
pub fn current(app: &crate::store::App) -> Computed {
    let st = app.st();
    compute(
        &st.cfg,
        &st.runs,
        &st.dismissed,
        &st.fixes,
        crate::store::now_secs(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::measure;
    use serde_json::json;

    const NOW: i64 = 1_796_900_000; // 2026-12-10

    fn case(run: u64, n: u32, scenario: &str, hits: Vec<Hit>, first_step: u64) -> CaseRec {
        let t = json!({"messages":[{"entry_id":"a","message":{"role":"assistant","content":[],"usage":{"input":first_step,"output":1,"cost_usd":0.1}}}]});
        let r = json!({"scenarios":[{"scenario_id":scenario}],"passed":true});
        let (mut case, _) = measure(&r, &t, run, &format!("art{n}"), None);
        case.key = format!("{run}/art{n}");
        CaseRec { case, hits }
    }

    fn hit(kind: Kind, key: &str, func: &str, weight: f64) -> Hit {
        Hit {
            kind,
            key: key.into(),
            func: func.into(),
            sig: key.into(),
            entry_id: Some("e1".into()),
            excerpt: "x".into(),
            count: 1.0,
            weight,
        }
    }

    #[test]
    fn hits_match_grouped_criteria_and_old_signature_keys() {
        let mut h = hit(
            Kind::CallError,
            "coder · serialization error",
            "coder::edit",
            1.0,
        );
        h.sig = "serialization error: invalid `files[#]`".into();
        assert!(hit_matches(
            Kind::CallError,
            "coder · serialization error",
            &h
        ));
        assert!(hit_matches(
            Kind::CallError,
            "serialization error: invalid `files[#]`",
            &h
        ));
        assert!(!hit_matches(
            Kind::CallError,
            "shell · serialization error",
            &h
        ));
        let c = hit(Kind::CriterionFailure, "memory_x · recall", "", 1.0);
        assert!(hit_matches(Kind::CriterionFailure, "recall", &c));
        assert!(!hit_matches(Kind::CriterionFailure, "other", &c));
        let mut case = case(1, 1, "s", vec![], 10).case;
        case.metrics.errors_by_signature.insert(
            "coder::edit · serialization error: invalid `files[#]`".into(),
            2,
        );
        assert_eq!(
            case_metric(
                Some((Kind::CallError, "serialization error: invalid `files[#]`")),
                &case
            ),
            Some(2.0)
        );
    }

    fn run_file(id: u64, source: RunSource, cases: Vec<CaseRec>) -> RunFile {
        RunFile {
            run: Run {
                gh_run_id: id,
                url: String::new(),
                title: String::new(),
                suite: "pr".into(),
                model: "m".into(),
                request: None,
                created_at: iso(NOW - 3600),
                conclusion: "success".into(),
                source,
                proof: None,
                harness_build: None,
                case_keys: vec![],
                cases_passed: 0,
                cases_total: 0,
                tokens_per_case: None,
                errors_per_case: None,
                ingest_error: None,
            },
            cases,
        }
    }

    fn compute_for(runs: Vec<RunFile>) -> Computed {
        let map = runs.into_iter().map(|r| (r.run.gh_run_id, r)).collect();
        compute(
            &Config::default(),
            &map,
            &BTreeMap::new(),
            &BTreeMap::new(),
            NOW,
        )
    }

    /// Two campaigns, `per_run` cases each, the first `failing` of each run with `hits`.
    fn two_runs(
        scenario: &str,
        per_run: u32,
        failing: u32,
        mk: impl Fn() -> Vec<Hit>,
    ) -> Vec<RunFile> {
        (1..=2)
            .map(|r| {
                let cases = (1..=per_run)
                    .map(|n| case(r, n, scenario, if n <= failing { mk() } else { vec![] }, 10))
                    .collect();
                run_file(r, RunSource::Ci, cases)
            })
            .collect()
    }

    #[test]
    fn needs_three_cases_in_two_campaigns() {
        let sig = "coder · invalid_args";
        let mk = || vec![hit(Kind::CallError, sig, "coder::edit", 100.0)];
        // 3 affected cases but all in one campaign
        let one_run = run_file(
            1,
            RunSource::Ci,
            (1..=5)
                .map(|n| case(1, n, "s", if n <= 3 { mk() } else { vec![] }, 10))
                .collect(),
        );
        assert!(compute_for(vec![one_run]).opportunities.is_empty());
        // 2 affected cases in 2 campaigns: below 3
        assert!(
            compute_for(two_runs("s", 3, 1, mk))
                .opportunities
                .is_empty()
        );
        // 4 affected over 2 campaigns
        let c = compute_for(two_runs("s", 3, 2, mk));
        assert_eq!((c.window.runs, c.window.cases), (2, 6));
        let o = &c.opportunities[0];
        assert_eq!(
            (o.kind, o.group, o.status),
            (Kind::CallError, Group::Reliability, OppStatus::Open)
        );
        assert_eq!((o.metric.cases_affected, o.metric.cases_total), (4, 6));
        assert!((o.metric.per_case - 4.0 / 6.0).abs() < 1e-9);
        assert!((o.impact.value - 400.0 / 6.0).abs() < 1e-9);
        assert_eq!(
            o.title,
            "`coder` calls fail with «invalid_args» in 4 of 6 s cases"
        );
        assert!(
            o.caveat
                .as_deref()
                .unwrap()
                .starts_with("Seen in one scenario only")
        );
        assert_eq!(o.total.unit, "tokens");
        assert!((o.total.value - 400.0).abs() < 1e-9, "impact x cases_total");
        assert_eq!(o.key, sig);
        assert_eq!(o.id, opportunity_id(Kind::CallError, sig), "ids are stable");
        assert!(o.evidence[0].run_url.contains("/actions/runs/"));
    }

    #[test]
    fn denominators_are_the_cases_of_the_scenarios_where_it_happened() {
        let mk = || vec![hit(Kind::CallError, "coder · sig", "coder::edit", 10.0)];
        let mut runs = two_runs("shell", 4, 2, mk);
        // 20 unrelated cases of another scenario must not dilute the numbers
        runs.push(run_file(
            3,
            RunSource::Ci,
            (1..=20).map(|n| case(3, n, "other", vec![], 10)).collect(),
        ));
        let c = compute_for(runs);
        assert_eq!(c.window.cases, 28);
        let o = &c.opportunities[0];
        assert_eq!((o.metric.cases_affected, o.metric.cases_total), (4, 8));
        assert_eq!(
            o.title,
            "`coder` calls fail with «sig» in 4 of 8 shell cases"
        );
        assert_eq!(o.scenarios, vec!["shell"]);
    }

    #[test]
    fn one_refusal_across_functions_is_one_opportunity_listing_them() {
        let runs: Vec<RunFile> = (1..=2)
            .map(|r| {
                run_file(
                    r,
                    RunSource::Ci,
                    vec![
                        case(
                            r,
                            1,
                            "a",
                            vec![hit(
                                Kind::CallError,
                                "coder · did not run: args",
                                "coder::create-file",
                                5.0,
                            )],
                            10,
                        ),
                        case(
                            r,
                            2,
                            "b",
                            vec![hit(
                                Kind::CallError,
                                "coder · did not run: args",
                                "coder::update-file",
                                5.0,
                            )],
                            10,
                        ),
                    ],
                )
            })
            .collect();
        let c = compute_for(runs);
        assert_eq!(c.opportunities.len(), 1);
        let o = &c.opportunities[0];
        assert_eq!(
            o.title,
            "`coder` calls fail with «did not run: args» in 4 of 4 cases of 2 scenarios"
        );
        assert!(o.detail.contains("coder::create-file, coder::update-file"));
    }

    #[test]
    fn proofs_and_old_runs_are_outside_the_window() {
        let mk = || vec![hit(Kind::CallError, "e", "f", 1.0)];
        let mut runs = two_runs("s", 3, 3, mk);
        runs[0].run.source = RunSource::Proof;
        assert!(
            compute_for(runs).opportunities.is_empty(),
            "a proof run is not baseline"
        );
        let mut runs = two_runs("s", 3, 3, mk);
        runs[1].run.created_at = iso(NOW - 30 * 86_400);
        assert!(
            compute_for(runs).opportunities.is_empty(),
            "an old run is out of the window"
        );
        assert_eq!(compute_for(two_runs("s", 3, 3, mk)).opportunities.len(), 1);
    }

    #[test]
    fn criterion_failure_needs_thirty_percent_and_three_failures() {
        let key = "s · crit";
        let mk = || vec![hit(Kind::CriterionFailure, key, "", 5.0)];
        // 2 failures of 6: below 3
        assert!(
            compute_for(two_runs("s", 3, 1, mk))
                .opportunities
                .is_empty()
        );
        // 4 of 20 = 20% < 30%
        assert!(
            compute_for(two_runs("s", 10, 2, mk))
                .opportunities
                .is_empty()
        );
        // 4 of 12 = 33%
        let c = compute_for(two_runs("s", 6, 2, mk));
        let o = &c.opportunities[0];
        assert_eq!(
            (o.group, o.impact.unit.as_str()),
            (Group::Quality, "points/case")
        );
        assert!((o.metric.per_case - 4.0 / 12.0).abs() < 1e-9);
        assert_eq!(o.title, "Criterion `crit` fails in 4 of 12 s cases (33%)");
    }

    #[test]
    fn first_step_miss_is_one_global_opportunity_with_the_mean_over_its_scenarios() {
        let mk = |n: u64| {
            vec![Hit {
                count: n as f64,
                ..hit(Kind::FirstStepMiss, "", "", n as f64)
            }]
        };
        let runs: Vec<RunFile> = (1..=2)
            .map(|r| {
                run_file(
                    r,
                    RunSource::Ci,
                    vec![
                        case(r, 1, "a", mk(4000), 4000),
                        case(r, 2, "b", mk(3000), 3000),
                        case(r, 3, "a", mk(2000), 2000),
                        case(r, 4, "b", vec![], 1000),
                        case(r, 5, "c", vec![], 10),
                    ],
                )
            })
            .collect();
        let c = compute_for(runs);
        assert_eq!(c.opportunities.len(), 1);
        let o = &c.opportunities[0];
        assert_eq!((o.kind, o.key.as_str()), (Kind::FirstStepMiss, ""));
        assert_eq!(o.scenarios, vec!["a", "b"]);
        assert_eq!((o.metric.cases_affected, o.metric.cases_total), (6, 8));
        assert_eq!(
            o.metric.per_case,
            (4000.0 + 3000.0 + 2000.0 + 1000.0) * 2.0 / 8.0
        );
    }

    #[test]
    fn ranking_follows_groups_and_dismissed_state_comes_from_the_overlay() {
        let mut runs = two_runs("s", 4, 3, || {
            vec![
                hit(Kind::RepeatedCall, "f", "f", 1000.0),
                hit(Kind::CallError, "e", "f", 1000.0),
            ]
        });
        // keep only the first hit kinds as built
        let map: BTreeMap<u64, RunFile> = runs.drain(..).map(|r| (r.run.gh_run_id, r)).collect();
        let id = opportunity_id(Kind::CallError, "e");
        let dismissed = BTreeMap::from([(id.clone(), "noise".to_string())]);
        let c = compute(&Config::default(), &map, &dismissed, &BTreeMap::new(), NOW);
        // the call error sits in one scenario, so it carries a caveat and ranks after the repeat
        assert_eq!(
            c.opportunities[0].kind,
            Kind::RepeatedCall,
            "no caveat first"
        );
        assert_eq!(c.opportunities[0].status, OppStatus::Open);
        assert_eq!(c.opportunities[1].status, OppStatus::Dismissed);
        assert_eq!(
            c.opportunities[1].dismissed_reason.as_deref(),
            Some("noise")
        );
    }

    #[test]
    fn case_metric_sums_a_signature_across_functions() {
        let mut c = case(1, 1, "s", vec![], 10).case;
        c.metrics
            .errors_by_signature
            .insert("a::x · refused".into(), 2);
        c.metrics
            .errors_by_signature
            .insert("a::y · refused".into(), 1);
        c.metrics
            .errors_by_signature
            .insert("b::y · other".into(), 5);
        assert_eq!(
            case_metric(Some((Kind::CallError, "a · refused")), &c),
            Some(3.0)
        );
        assert_eq!(case_metric(None, &c), Some(11.0));
    }

    #[test]
    fn caveats_total_and_ordering() {
        // criterion failing everywhere (a), a notice in every case (b), fp refusals (e), a real error without caveat
        let runs: Vec<RunFile> = (1..=2)
            .map(|r| {
                run_file(
                    r,
                    RunSource::Ci,
                    (1..=3)
                        .map(|n| {
                            let scenario = if n <= 2 { "a" } else { "b" };
                            let mut hits = vec![hit(Kind::NoticeWeight, "hook:x", "", 50.0)];
                            if n != 2 {
                                hits.push(hit(
                                    Kind::CallError,
                                    "fp · refused: batch",
                                    "fp::batch",
                                    30.0,
                                ));
                            }
                            if n <= 2 {
                                hits.push(hit(Kind::CriterionFailure, "a · crit", "", 5.0));
                            }
                            if n == 2 || n == 3 {
                                hits.push(hit(
                                    Kind::CallError,
                                    "coder · real",
                                    "coder::edit",
                                    1000.0,
                                ));
                            }
                            case(r, n, scenario, hits, 10)
                        })
                        .collect(),
                )
            })
            .collect();
        let c = compute_for(runs);
        let by = |key: &str| c.opportunities.iter().find(|o| o.key == key).unwrap();
        assert!(
            by("crit")
                .caveat
                .as_deref()
                .unwrap()
                .starts_with("Fails in almost every case")
        );
        assert!(
            !by("hook:x")
                .caveat
                .as_deref()
                .unwrap_or("")
                .starts_with("Present in nearly every case"),
            "a notice in every case is a size to cut, not a reason to fold it"
        );
        assert!(
            by("fp · refused: batch")
                .caveat
                .as_deref()
                .unwrap()
                .contains("refusals by design")
        );
        assert_eq!(by("coder · real").caveat.as_deref(), None);
        assert_eq!(c.opportunities[0].key, "coder · real", "no caveat first");
        // within the caveated tail too: reliability, efficiency, quality
        let groups: Vec<Group> = c.opportunities[1..].iter().map(|o| o.group).collect();
        assert_eq!(
            groups,
            vec![Group::Reliability, Group::Efficiency, Group::Quality],
            "{groups:?}"
        );
    }

    fn coding_fix(id: &str, opp_id: &str, opp: Opportunity) -> FixRec {
        FixRec {
            fix: Fix {
                id: id.into(),
                origin: "api".into(),
                opportunity_id: Some(opp_id.into()),
                objective: String::new(),
                notes: None,
                status: FixStatus::Coding,
                stage_detail: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
                base_sha: None,
                branch: None,
                worktree: None,
                claude: ClaudeInfo::default(),
                commits: vec![],
                diff_stat: None,
                changed_paths: vec![],
                proof: None,
                verdict: None,
                verdict_reason: None,
                pull_request: None,
                pr_preview: None,
                attempts: vec![],
                diff_note: None,
                attempt: 0,
                briefing: None,
                requested_scenarios: vec![],
                requested_by: None,
                scenario_rates: vec![],
                targeted: None,
                error: None,
            },
            spec: None,
            attempts: vec![],
            opp: Some(opp),
            attempt: 1,
            claude_pid: None,
            claude_log: None,
        }
    }

    #[test]
    fn criteria_group_across_scenarios_and_fixes_follow_their_cases() {
        // the same criterion fails in scenarios a and b: one opportunity
        let runs: Vec<RunFile> = (1..=2)
            .map(|r| {
                run_file(
                    r,
                    RunSource::Ci,
                    (1..=4)
                        .map(|n| {
                            let sc = if n <= 2 { "a" } else { "b" };
                            let hits = if n % 2 == 1 {
                                vec![hit(
                                    Kind::CriterionFailure,
                                    &format!("{sc} · crit"),
                                    "",
                                    5.0,
                                )]
                            } else {
                                vec![]
                            };
                            case(r, n, sc, hits, 10)
                        })
                        .collect(),
                )
            })
            .collect();
        let c = compute_for(runs.clone());
        assert_eq!(c.opportunities.len(), 1);
        let o = &c.opportunities[0];
        assert_eq!((o.key.as_str(), o.scenarios.len()), ("crit", 2));
        assert_eq!((o.metric.cases_affected, o.metric.cases_total), (4, 8));
        // a fix started on the old per-scenario opportunity still links by its cases
        let mut old = o.clone();
        old.id = "op_old".into();
        old.key = "a · crit".into();
        let rec = coding_fix("fx_1", "op_old", old);
        let map: BTreeMap<u64, RunFile> = runs.into_iter().map(|r| (r.run.gh_run_id, r)).collect();
        let fixes = BTreeMap::from([("fx_1".to_string(), rec)]);
        let c = compute(&Config::default(), &map, &BTreeMap::new(), &fixes, NOW);
        assert_eq!(c.opportunities[0].status, OppStatus::Fixing);
        assert_eq!(c.opportunities[0].fix_ids, vec!["fx_1"]);
    }

    #[test]
    fn a_fix_does_not_spread_to_other_errors_in_the_same_cases() {
        let runs = two_runs("s", 4, 3, || {
            vec![
                Hit {
                    entry_id: Some("e1".into()),
                    ..hit(Kind::CallError, "coder · a", "coder::x", 1000.0)
                },
                Hit {
                    entry_id: Some("e2".into()),
                    ..hit(Kind::CallError, "coder · b", "coder::x", 1000.0)
                },
            ]
        });
        let first = compute_for(runs.clone());
        let a = first
            .opportunities
            .iter()
            .find(|o| o.key == "coder · a")
            .unwrap()
            .clone();
        let mut fixes = BTreeMap::new();
        let rec = coding_fix("fx_a", "op_gone", a);
        fixes.insert("fx_a".to_string(), rec);
        let map: BTreeMap<u64, RunFile> = runs.into_iter().map(|r| (r.run.gh_run_id, r)).collect();
        let c = compute(&Config::default(), &map, &BTreeMap::new(), &fixes, NOW);
        let ids = |k: &str| {
            c.opportunities
                .iter()
                .find(|o| o.key == k)
                .unwrap()
                .fix_ids
                .clone()
        };
        assert_eq!(ids("coder · a"), vec!["fx_a"]);
        assert!(ids("coder · b").is_empty());
    }

    #[test]
    fn prefix_detail_breaks_changes_down() {
        let mk = |sig: &str| Hit {
            sig: sig.into(),
            ..hit(Kind::PrefixChange, "", "", 1.0)
        };
        let runs: Vec<RunFile> = (1..=2)
            .map(|r| {
                run_file(
                    r,
                    RunSource::Ci,
                    (1..=4)
                        .map(|n| {
                            case(
                                r,
                                n,
                                "s",
                                vec![mk(["system", "tools", "both", "both"][n as usize - 1])],
                                10,
                            )
                        })
                        .collect(),
                )
            })
            .collect();
        let o = &compute_for(runs).opportunities[0];
        assert!(
            o.detail
                .contains("the system prompt changed 2 times, the tools 2 times, both 4 times"),
            "{}",
            o.detail
        );
    }
}
