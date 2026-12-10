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
pub fn case_metric(opp: Option<(Kind, &str)>, case: &Case) -> Option<f64> {
    let m = &case.metrics;
    let Some((kind, key)) = opp else {
        return Some(m.tokens as f64);
    };
    let scoped = |scenario: &str| (case.scenario_id == scenario).then_some(());
    Some(match kind {
        Kind::CallError => *m.errors_by_signature.get(key).unwrap_or(&0) as f64,
        Kind::RepeatedCall => m.by_function.get(key).map_or(0, |f| f.repeats) as f64,
        Kind::Rediscovery => m.rediscoveries as f64,
        Kind::NoticeWeight => *m.notice_chars_by_kind.get(key).unwrap_or(&0) as f64,
        Kind::PrefixChange => m.prefix_changes as f64,
        Kind::FirstStepMiss => {
            scoped(key)?;
            m.first_step_uncached as f64
        }
        Kind::CriterionFailure => {
            let (scenario, criterion) = key.split_once(" · ")?;
            scoped(scenario)?;
            f64::from(
                case.criteria
                    .iter()
                    .any(|c| c.id == criterion && c.outcome == "failed"),
            )
        }
    })
}

fn describe(
    kind: Kind,
    key: &str,
    per_case: f64,
    affected: u64,
    total: u64,
    occ: usize,
) -> (String, String) {
    let seen = format!("Visto {occ} vezes em {affected} de {total} casos.");
    match kind {
        Kind::CallError => {
            let (f, sig) = key.split_once(" · ").unwrap_or((key, ""));
            (
                format!("`{f}` falha com «{sig}»"),
                format!(
                    "{seen} Cada erro custa um passo do modelo e costuma levar a uma nova tentativa ({per_case:.2} erros por caso)."
                ),
            )
        }
        Kind::RepeatedCall => (
            format!("O Harness repete chamadas de `{key}` com o mesmo payload"),
            format!(
                "{seen} A mesma função com os mesmos argumentos foi chamada de novo no mesmo caso ({per_case:.2} repetições por caso), e o resultado repetido volta ao contexto."
            ),
        ),
        Kind::Rediscovery => (
            "O Harness redescobre contratos que já estão no contexto".to_string(),
            format!(
                "{seen} `engine::functions::info` foi chamada só para receber a marca `unchanged_in_context` ({per_case:.2} por caso)."
            ),
        ),
        Kind::NoticeWeight => (
            format!("O aviso `{key}` pesa no contexto de cada passo"),
            format!(
                "{seen} Em média {per_case:.0} caracteres de aviso por caso, repetidos em todos os passos seguintes."
            ),
        ),
        Kind::PrefixChange => (
            "O prefixo em cache (sistema ou ferramentas) muda no meio da sessão".to_string(),
            format!(
                "{seen} Cada troca invalida o cache e reenvia o histórico como entrada nova ({per_case:.2} trocas por caso)."
            ),
        ),
        Kind::FirstStepMiss => (
            format!("O primeiro passo de `{key}` envia muita entrada fora do cache"),
            format!("{seen} Média de {per_case:.0} tokens de entrada sem cache no primeiro passo."),
        ),
        Kind::CriterionFailure => {
            let (scenario, criterion) = key.split_once(" · ").unwrap_or(("", key));
            (
                format!(
                    "O critério `{criterion}` falha em {:.0}% dos casos de `{scenario}`",
                    per_case * 100.0
                ),
                format!("{seen} O critério é avaliado pelo E2E e perde pontos do cenário."),
            )
        }
    }
}

type HitRef<'a> = (&'a RunFile, &'a CaseRec, &'a Hit);

/// Up to 10 evidences, one per case first, heaviest first.
fn pick_evidence(hits: &[HitRef], e2e_repo: &str) -> Vec<Evidence> {
    let mut order: Vec<usize> = (0..hits.len()).collect();
    order.sort_by(|a, b| hits[*b].2.weight.total_cmp(&hits[*a].2.weight));
    let mut seen = BTreeSet::new();
    let (mut first, mut rest) = (vec![], vec![]);
    for i in order {
        if seen.insert(&hits[i].1.case.key) {
            first.push(i);
        } else {
            rest.push(i);
        }
    }
    first
        .into_iter()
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
    let mut per_scenario: BTreeMap<&str, u64> = BTreeMap::new();
    let mut first_step_sum: BTreeMap<&str, f64> = BTreeMap::new();
    let mut groups: BTreeMap<(Kind, &str), Vec<HitRef>> = BTreeMap::new();
    for (rf, rec) in &all {
        *per_scenario.entry(&rec.case.scenario_id).or_default() += 1;
        *first_step_sum.entry(&rec.case.scenario_id).or_default() +=
            rec.case.metrics.first_step_uncached as f64;
        for hit in &rec.hits {
            groups
                .entry((hit.kind, &hit.key))
                .or_default()
                .push((rf, rec, hit));
        }
    }

    let mut out = vec![];
    for ((kind, key), hits) in groups {
        let affected = hits
            .iter()
            .map(|h| &h.1.case.key)
            .collect::<BTreeSet<_>>()
            .len() as u64;
        let scenarios: BTreeSet<String> =
            hits.iter().map(|h| h.1.case.scenario_id.clone()).collect();
        let scoped = matches!(kind, Kind::FirstStepMiss | Kind::CriterionFailure);
        let total = if scoped {
            per_scenario
                .get(hits[0].1.case.scenario_id.as_str())
                .copied()
                .unwrap_or(0)
        } else {
            all.len() as u64
        };
        let passes = if kind == Kind::CriterionFailure {
            affected >= 3 && affected as f64 >= 0.2 * total as f64
        } else {
            hits.len() >= 2 && affected >= 2
        };
        if !passes || total == 0 {
            continue;
        }
        let n = total as f64;
        let per_case = match kind {
            Kind::FirstStepMiss => {
                first_step_sum
                    .get(hits[0].1.case.scenario_id.as_str())
                    .copied()
                    .unwrap_or(0.0)
                    / n
            }
            Kind::CriterionFailure => affected as f64 / n,
            _ => hits.iter().map(|h| h.2.count).sum::<f64>() / n,
        };
        let id = opportunity_id(kind, key);
        let (title, detail) = describe(kind, key, per_case, affected, total, hits.len());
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
        let mine: Vec<&FixRec> = fixes
            .values()
            .filter(|f| f.fix.opportunity_id.as_deref() == Some(&id))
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
            impact: Impact {
                value: hits.iter().map(|h| h.2.weight).sum::<f64>() / n,
                unit: if kind == Kind::CriterionFailure {
                    "points/case"
                } else {
                    "tokens/case"
                }
                .into(),
                note: "estimated".into(),
            },
            scenarios: scenarios.into_iter().collect(),
            evidence: pick_evidence(&hits, &cfg.e2e_repo),
            first_seen: hits.iter().map(seen_at).min().unwrap_or_default(),
            last_seen: hits.iter().map(seen_at).max().unwrap_or_default(),
            status,
            dismissed_reason,
            fix_ids: mine.iter().map(|f| f.fix.id.clone()).collect(),
        });
    }
    let rank = |g: Group| match g {
        Group::Reliability => 0,
        Group::Efficiency => 1,
        Group::Quality => 2,
    };
    out.sort_by(|a, b| {
        rank(a.group)
            .cmp(&rank(b.group))
            .then(b.impact.value.total_cmp(&a.impact.value))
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

    fn hit(kind: Kind, key: &str, weight: f64) -> Hit {
        Hit {
            kind,
            key: key.into(),
            entry_id: Some("e1".into()),
            excerpt: "x".into(),
            count: 1.0,
            weight,
        }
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

    #[test]
    fn needs_two_occurrences_in_two_cases() {
        let sig = "coder::edit · invalid_args";
        let one_case_twice = run_file(
            1,
            RunSource::Ci,
            vec![
                case(
                    1,
                    1,
                    "s",
                    vec![
                        hit(Kind::CallError, sig, 100.0),
                        hit(Kind::CallError, sig, 100.0),
                    ],
                    10,
                ),
                case(1, 2, "s", vec![], 10),
            ],
        );
        assert!(
            compute_for(vec![one_case_twice]).opportunities.is_empty(),
            "2 hits in 1 case is not a pattern"
        );

        let two_cases = run_file(
            2,
            RunSource::Ci,
            vec![
                case(2, 1, "s", vec![hit(Kind::CallError, sig, 100.0)], 10),
                case(2, 2, "t", vec![hit(Kind::CallError, sig, 300.0)], 10),
                case(2, 3, "t", vec![], 10),
                case(2, 4, "t", vec![], 10),
            ],
        );
        let c = compute_for(vec![two_cases]);
        assert_eq!((c.window.runs, c.window.cases), (1, 4));
        let o = &c.opportunities[0];
        assert_eq!(
            (o.kind, o.group, o.status),
            (Kind::CallError, Group::Reliability, OppStatus::Open)
        );
        assert_eq!((o.metric.cases_affected, o.metric.cases_total), (2, 4));
        assert_eq!(o.metric.per_case, 0.5);
        assert_eq!(o.impact.value, 100.0, "(100 + 300) / 4 cases");
        assert_eq!(o.scenarios, vec!["s", "t"]);
        assert_eq!(o.evidence[0].excerpt, "x");
        assert!(o.evidence[0].run_url.ends_with("/actions/runs/2"));
        assert_eq!(o.id, opportunity_id(Kind::CallError, sig), "ids are stable");
    }

    #[test]
    fn proofs_and_old_runs_are_outside_the_window() {
        let sig = "f · e";
        let mk = |id, source| {
            run_file(
                id,
                source,
                vec![
                    case(id, 1, "s", vec![hit(Kind::CallError, sig, 1.0)], 10),
                    case(id, 2, "s", vec![hit(Kind::CallError, sig, 1.0)], 10),
                ],
            )
        };
        let mut old = mk(3, RunSource::Ci);
        old.run.created_at = iso(NOW - 30 * 86_400);
        assert!(
            compute_for(vec![mk(1, RunSource::Proof), old])
                .opportunities
                .is_empty()
        );
        assert_eq!(
            compute_for(vec![mk(2, RunSource::Ci)]).opportunities.len(),
            1
        );
    }

    #[test]
    fn criterion_failure_needs_three_cases_and_twenty_percent() {
        let key = "s · crit";
        let failing = |n| case(1, n, "s", vec![hit(Kind::CriterionFailure, key, 5.0)], 10);
        let ok = |n| case(1, n, "s", vec![], 10);
        let two = run_file(1, RunSource::Ci, vec![failing(1), failing(2), ok(3)]);
        assert!(
            compute_for(vec![two]).opportunities.is_empty(),
            "only 2 cases"
        );
        let three_of_twenty = run_file(
            1,
            RunSource::Ci,
            (1..=3).map(failing).chain((4..=20).map(ok)).collect(),
        );
        assert!(
            compute_for(vec![three_of_twenty]).opportunities.is_empty(),
            "15% < 20%"
        );
        let three_of_ten = run_file(
            1,
            RunSource::Ci,
            (1..=3).map(failing).chain((4..=10).map(ok)).collect(),
        );
        let o = &compute_for(vec![three_of_ten]).opportunities[0];
        assert_eq!(
            (o.group, o.metric.per_case, o.impact.value),
            (Group::Quality, 0.3, 1.5)
        );
    }

    #[test]
    fn first_step_metric_is_the_mean_over_the_scenario_and_ranking_follows_groups() {
        let hits = |n| {
            vec![Hit {
                count: n as f64,
                weight: n as f64,
                ..hit(Kind::FirstStepMiss, "s", 0.0)
            }]
        };
        let runs = vec![run_file(
            1,
            RunSource::Ci,
            vec![
                case(1, 1, "s", hits(4000), 4000),
                case(1, 2, "s", hits(3000), 3000),
                case(1, 3, "s", vec![], 1000),
                case(1, 4, "s", vec![hit(Kind::CallError, "f · e", 50.0)], 10),
                case(1, 5, "s", vec![hit(Kind::CallError, "f · e", 50.0)], 10),
            ],
        )];
        let c = compute_for(runs);
        assert_eq!(
            c.opportunities[0].kind,
            Kind::CallError,
            "reliability first"
        );
        let fs = &c.opportunities[1];
        assert_eq!(fs.kind, Kind::FirstStepMiss);
        assert_eq!(
            fs.metric.per_case,
            (4000.0 + 3000.0 + 1000.0 + 10.0 + 10.0) / 5.0
        );
        assert_eq!(fs.impact.value, 7000.0 / 5.0);
    }

    #[test]
    fn dismissed_and_fixing_states_come_from_the_overlay_and_fixes() {
        let sig = "f · e";
        let runs = vec![run_file(
            1,
            RunSource::Ci,
            vec![
                case(1, 1, "s", vec![hit(Kind::CallError, sig, 1.0)], 10),
                case(1, 2, "s", vec![hit(Kind::CallError, sig, 1.0)], 10),
            ],
        )];
        let map: BTreeMap<u64, RunFile> = runs.into_iter().map(|r| (r.run.gh_run_id, r)).collect();
        let id = opportunity_id(Kind::CallError, sig);
        let dismissed = BTreeMap::from([(id.clone(), "noise".to_string())]);
        let c = compute(&Config::default(), &map, &dismissed, &BTreeMap::new(), NOW);
        assert_eq!(c.opportunities[0].status, OppStatus::Dismissed);
        assert_eq!(
            c.opportunities[0].dismissed_reason.as_deref(),
            Some("noise")
        );
    }
}
