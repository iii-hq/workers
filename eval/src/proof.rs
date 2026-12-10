//! The proof: a custom suite and two pinned stacks, dispatched twice (control
//! at the base commit, candidate at the fix), compared with Mann-Whitney.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::fix::{Stop, check_cancel, set_stage};
use crate::gh;
use crate::ingest::{self, GhRun};
use crate::measure::mean;
use crate::opportunities::{self, case_metric};
use crate::store::{ApiError, App, CaseRec, R, iso, now_secs};
use crate::types::*;

/// The decision thresholds, one place for the verdict and the sentence that states it.
const IMPROVE_PCT: f64 = 5.0;
const ALPHA: f64 = 0.1;

const NOT_FOUND_AFTER: Duration = Duration::from_secs(20 * 60);

pub fn request(fix_id: &str, attempt: u64, side: Side) -> String {
    let side = if side == Side::Control {
        "control"
    } else {
        "candidate"
    };
    if attempt <= 1 {
        format!("eval-{fix_id}-{side}")
    } else {
        format!("eval-{fix_id}-a{attempt}-{side}")
    }
}

pub fn suite_json(
    fix_id: &str,
    scenarios: &[String],
    repetitions: u64,
    label: &str,
    purpose: &str,
) -> Value {
    json!({
        // the E2E runner wants a lowercase kebab-case id
        "id": format!("eval-{}", fix_id.replace('_', "-").to_lowercase()),
        "label": label,
        "purpose": purpose,
        "scenarios": scenarios,
        "repetitions": repetitions,
        "technical_retries": 0,
        "lane": "local-pr",
        "metrics": ["completion_rate"],
        "modules": [],
    })
}

/// Rewrite a stack so each of `dirs` is built from `commit` of `repo`.
/// Containers are matched by name or by `package://<dir>`; an absent one is added.
pub fn pin_stack(yaml: &str, repo: &str, commit: &str, dirs: &[String]) -> R<String> {
    use serde_yaml_ng::{Mapping, Value as Y};
    let mut doc: Y =
        serde_yaml_ng::from_str(yaml).map_err(|e| ApiError::new("stack", e.to_string()))?;
    let containers = doc
        .get_mut("containers")
        .and_then(Y::as_mapping_mut)
        .ok_or_else(|| ApiError::new("stack", "the stack has no `containers` mapping"))?;
    for dir in dirs {
        let package = format!("package://{dir}");
        let found = containers
            .iter()
            .find(|(k, v)| {
                k.as_str() == Some(dir) || v.get("worker").and_then(Y::as_str) == Some(&package)
            })
            .map(|(k, _)| k.clone());
        let entry = match found {
            Some(k) => containers.get_mut(&k).and_then(Y::as_mapping_mut),
            None => {
                let mut m = Mapping::new();
                m.insert("worker".into(), package.clone().into());
                containers.insert(dir.clone().into(), Y::Mapping(m));
                containers.get_mut(dir.as_str()).and_then(Y::as_mapping_mut)
            }
        }
        .ok_or_else(|| ApiError::new("stack", format!("container {dir} is not a mapping")))?;
        entry.remove("version");
        entry.insert("commit".into(), commit.into());
        entry.insert("repository".into(), repo.into());
        entry.insert("path".into(), dir.clone().into());
    }
    serde_yaml_ng::to_string(&doc).map_err(|e| ApiError::new("stack", e.to_string()))
}

// ---------- Mann-Whitney ----------

fn phi(z: f64) -> f64 {
    // Abramowitz-Stegun 7.1.26 erf, |error| < 1.5e-7
    let x = z.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-x * x).exp();
    if z >= 0.0 {
        0.5 * (1.0 + erf)
    } else {
        0.5 * (1.0 - erf)
    }
}

/// Two-sided Mann-Whitney U p-value. Exact (permutation of the midranks)
/// up to 24 observations, normal approximation with tie and continuity
/// correction beyond. `None` when a side is empty.
/// Van Elteren's stratified Wilcoxon test, two-sided, normal approximation:
/// rank sums within each stratum (scenario), weighted by 1/(n+1), so scenarios
/// with different baselines are not pooled into one ranking. One stratum is
/// plain Mann-Whitney (exact for small samples).
pub fn van_elteren(strata: &[(Vec<f64>, Vec<f64>)]) -> Option<f64> {
    let used: Vec<&(Vec<f64>, Vec<f64>)> = strata
        .iter()
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .collect();
    match used.as_slice() {
        [] => return None,
        [(a, b)] => return mann_whitney(a, b),
        _ => {}
    }
    let (mut t, mut e, mut v) = (0.0, 0.0, 0.0);
    for (a, b) in used {
        let mut all: Vec<(f64, bool)> = a
            .iter()
            .map(|x| (*x, true))
            .chain(b.iter().map(|x| (*x, false)))
            .collect();
        all.sort_by(|x, y| x.0.total_cmp(&y.0));
        let n = all.len();
        let (mut w, mut ties, mut i) = (0.0, 0.0, 0);
        while i < n {
            let mut j = i;
            while j + 1 < n && all[j + 1].0 == all[i].0 {
                j += 1;
            }
            let rank = (i + j + 2) as f64 / 2.0;
            w += rank * all[i..=j].iter().filter(|x| x.1).count() as f64;
            let k = (j - i + 1) as f64;
            ties += k * k * k - k;
            i = j + 1;
        }
        let (n1, n2, nf) = (a.len() as f64, b.len() as f64, n as f64);
        let weight = 1.0 / (nf + 1.0);
        t += weight * w;
        e += weight * n1 * (nf + 1.0) / 2.0;
        v += weight * weight * n1 * n2 / 12.0 * ((nf + 1.0) - ties / (nf * (nf - 1.0)));
    }
    if v <= 0.0 {
        return Some(1.0);
    }
    let z = (t - e).abs() / v.sqrt();
    Some((2.0 * (1.0 - phi(z))).min(1.0))
}

pub fn mann_whitney(a: &[f64], b: &[f64]) -> Option<f64> {
    let (n1, n2) = (a.len(), b.len());
    if n1 == 0 || n2 == 0 {
        return None;
    }
    let n = n1 + n2;
    let mut all: Vec<(f64, bool)> = a
        .iter()
        .map(|v| (*v, true))
        .chain(b.iter().map(|v| (*v, false)))
        .collect();
    all.sort_by(|x, y| x.0.total_cmp(&y.0));
    // doubled midranks, so they stay integers: rank i..=j (1-based) -> i + j
    let mut doubled = vec![0usize; n];
    let mut tie_term = 0.0;
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && all[j + 1].0 == all[i].0 {
            j += 1;
        }
        for d in doubled.iter_mut().take(j + 1).skip(i) {
            *d = i + j + 2;
        }
        let t = (j - i + 1) as f64;
        tie_term += t * t * t - t;
        i = j + 1;
    }
    let observed: usize = (0..n).filter(|k| all[*k].1).map(|k| doubled[k]).sum();
    if n <= 24 {
        let max: usize = doubled.iter().sum();
        let mut dp = vec![vec![0f64; max + 1]; n1 + 1];
        dp[0][0] = 1.0;
        for w in &doubled {
            for k in (0..n1).rev() {
                for s in (0..=max - w).rev() {
                    let c = dp[k][s];
                    if c > 0.0 {
                        dp[k + 1][s + w] += c;
                    }
                }
            }
        }
        let total: f64 = dp[n1].iter().sum();
        let le: f64 = dp[n1][..=observed].iter().sum::<f64>() / total;
        let ge: f64 = dp[n1][observed..].iter().sum::<f64>() / total;
        return Some((2.0 * le.min(ge)).min(1.0));
    }
    let (f1, f2, fnn) = (n1 as f64, n2 as f64, n as f64);
    let u = observed as f64 / 2.0 - f1 * (f1 + 1.0) / 2.0;
    let var = f1 * f2 / 12.0 * ((fnn + 1.0) - tie_term / (fnn * (fnn - 1.0)));
    if var <= 0.0 {
        return Some(1.0);
    }
    let z = ((u - f1 * f2 / 2.0).abs() - 0.5).max(0.0) / var.sqrt();
    Some((2.0 * (1.0 - phi(z))).clamp(0.0, 1.0))
}

// ---------- comparison and verdict ----------

pub struct Outcome {
    pub comparison: MetricComparison,
    pub secondary: Vec<MetricComparison>,
    pub guardrails: Vec<Guardrail>,
    pub verdict: Verdict,
    pub reason: String,
}

fn side_stat(values: &[f64]) -> SideStat {
    let m = mean(values);
    let sd = m.filter(|_| values.len() > 1).map(|m| {
        (values.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (values.len() - 1) as f64).sqrt()
    });
    SideStat {
        mean: m,
        n: values.len() as u64,
        sd,
        values: values.to_vec(),
    }
}

fn comparison(name: &str, unit: &str, c: &[f64], k: &[f64]) -> MetricComparison {
    let (cs, ks) = (side_stat(c), side_stat(k));
    let delta_pct = match (cs.mean, ks.mean) {
        (Some(cm), Some(km)) if cm > 0.0 => Some((km - cm) / cm * 100.0),
        _ => None,
    };
    MetricComparison {
        name: name.into(),
        unit: unit.into(),
        control: cs,
        candidate: ks,
        delta_pct,
        p_value: mann_whitney(c, k),
        test: "Mann-Whitney U, two-sided".into(),
    }
}

/// `opp` is the opportunity's (kind, key, metric name, unit); `None` compares tokens.
/// `expected` is scenarios x repetitions; `complete` is whether both runs finished.
pub fn compare(
    opp: Option<(Kind, &str, &str, &str)>,
    ctrl: &[&Case],
    cand: &[&Case],
    expected: usize,
    complete: bool,
) -> Outcome {
    let sel = opp.map(|(k, key, _, _)| (k, key));
    let values = |cases: &[&Case]| {
        cases
            .iter()
            .filter_map(|c| case_metric(sel, c))
            .collect::<Vec<f64>>()
    };
    let (name, unit) = opp.map_or(("tokens", "tokens/case"), |(_, _, n, u)| (n, u));
    // several scenarios have different baselines: test within each, combined
    let scenarios: BTreeSet<&str> = ctrl
        .iter()
        .chain(cand.iter())
        .map(|c| c.scenario_id.as_str())
        .collect();
    let stratify = |m: &mut MetricComparison, f: &dyn Fn(&Case) -> Option<f64>| {
        if scenarios.len() < 2 {
            return;
        }
        let side = |cases: &[&Case], sc: &str| -> Vec<f64> {
            cases
                .iter()
                .filter(|c| c.scenario_id == sc)
                .filter_map(|c| f(c))
                .collect()
        };
        let strata: Vec<(Vec<f64>, Vec<f64>)> = scenarios
            .iter()
            .map(|sc| (side(ctrl, sc), side(cand, sc)))
            .collect();
        m.p_value = van_elteren(&strata);
        m.test = "van Elteren (Mann-Whitney within each scenario), two-sided".into();
    };
    let mut main = comparison(name, unit, &values(ctrl), &values(cand));
    stratify(&mut main, &|c| case_metric(sel, c));
    let all = |cases: &[&Case], f: &dyn Fn(&Case) -> f64| {
        cases.iter().map(|c| f(c)).collect::<Vec<f64>>()
    };
    let mut secondary = vec![];
    for (n, u, f) in [
        (
            "tokens",
            "tokens/case",
            (|c: &Case| c.metrics.tokens as f64) as fn(&Case) -> f64,
        ),
        ("input_tokens", "uncached input tokens/case", |c| {
            c.metrics.input_uncached as f64
        }),
        // a smaller prompt mostly lands here: the stable prefix is cached
        ("cached_input_tokens", "cache-read input tokens/case", |c| {
            c.metrics.cache_read as f64
        }),
        ("output_tokens", "output tokens/case", |c| {
            c.metrics.output as f64
        }),
        ("call_errors", "errors/case", |c| {
            c.metrics.call_errors as f64
        }),
        ("steps", "steps/case", |c| c.metrics.steps as f64),
    ] {
        if n != name {
            let mut m = comparison(n, u, &all(ctrl, &f), &all(cand, &f));
            stratify(&mut m, &|c| Some(f(c)));
            secondary.push(m);
        }
    }
    // Guardrails: no worse than the control, with a tolerance of one case.
    let pass = |cases: &[&Case]| mean(&all(cases, &|c| f64::from(c.passed)));
    let score = |cases: &[&Case]| {
        mean(
            &cases
                .iter()
                .filter(|c| c.score.possible > 0.0)
                .map(|c| c.score.awarded / c.score.possible)
                .collect::<Vec<_>>(),
        )
    };
    let tol = if cand.is_empty() {
        0.0
    } else {
        1.0 / cand.len() as f64
    };
    let guard = |n: &str, c: Option<f64>, k: Option<f64>| Guardrail {
        name: n.into(),
        control: c,
        candidate: k,
        ok: match (c, k) {
            (Some(c), Some(k)) => k + 1e-9 >= c - tol,
            _ => true,
        },
    };
    let guardrails = vec![
        guard("pass rate", pass(ctrl), pass(cand)),
        guard("mean score", score(ctrl), score(cand)),
    ];

    let (verdict, mut reason) = decide(
        &main,
        &guardrails,
        ctrl.len(),
        cand.len(),
        expected,
        complete,
    );
    if verdict != Verdict::Inconclusive
        && let Some(t) = secondary_moves(&secondary)
    {
        reason += &t;
    }
    Outcome {
        comparison: main,
        secondary,
        guardrails,
        verdict,
        reason,
    }
}

/// The rule the verdict follows, in one sentence, from the real thresholds.
pub fn rule(metric: &str) -> String {
    format!(
        "Improved when {metric} per case drops by at least {IMPROVE_PCT:.0}% with p ≤ {ALPHA:.2} (Mann-Whitney, two-sided; with several scenarios, van Elteren: ranked within each scenario) and pass rate and mean score stay within one case of the control; a regression when it rises with p ≤ {ALPHA:.2} or a guardrail fails; inconclusive when either side is missing cases or every case has the same value on both sides."
    )
}

fn decide(
    main: &MetricComparison,
    guards: &[Guardrail],
    nc: usize,
    nk: usize,
    expected: usize,
    complete: bool,
) -> (Verdict, String) {
    if !complete || nc != expected || nk != expected || expected == 0 {
        return (
            Verdict::Inconclusive,
            format!(
                "Missing cases or unfinished run: control {nc}, candidate {nk}, expected {expected} per side."
            ),
        );
    }
    if let Some(g) = guards.iter().find(|g| !g.ok) {
        return (
            Verdict::Regression,
            format!(
                "Guardrail \"{}\" got worse ({:.2} to {:.2}).",
                g.name,
                g.control.unwrap_or(0.0),
                g.candidate.unwrap_or(0.0)
            ),
        );
    }
    let p = main.p_value.unwrap_or(1.0);
    let (cm, km) = (
        main.control.mean.unwrap_or(0.0),
        main.candidate.mean.unwrap_or(0.0),
    );
    let fixed = deterministic(main);
    let sentence = |verb: &str, tail: &str| {
        let d = main
            .delta_pct
            .map_or("n/a".to_string(), |d| format!("{d:+.0}%"));
        if fixed {
            format!(
                "{} {verb} from {cm:.2} to {km:.2} in every case of each side ({d}; no spread, so no test is needed: this is a size, and only the guardrails speak for behavior){tail}",
                main.name
            )
        } else {
            format!(
                "{} {verb} from {cm:.2} to {km:.2} per case ({d}, p={p:.3}){tail}",
                main.name
            )
        }
    };
    let p = if fixed { 0.0 } else { p };
    if flat(main) {
        return (Verdict::Inconclusive, flat_reason(main));
    }
    if p <= ALPHA && km > cm {
        (Verdict::Regression, sentence("rose", "."))
    } else if p <= ALPHA && main.delta_pct.is_some_and(|d| d <= -IMPROVE_PCT) {
        (
            Verdict::Improved,
            sentence("dropped", &guard_tail(guards)),
        )
    } else {
        let lean = match main.delta_pct {
            Some(d) if d >= 10.0 => {
                format!(" The candidate leaned the wrong way ({d:+.0}%), not significantly.")
            }
            _ => String::new(),
        };
        (
            Verdict::NoChange,
            sentence("did not change significantly", ".") + &lean + &detectable(main),
        )
    }
}

/// Every case had one same value on both sides: the cases never met the change.
pub fn flat(c: &MetricComparison) -> bool {
    let (a, b) = (&c.control, &c.candidate);
    a.n > 0
        && b.n > 0
        && a.sd.is_some_and(|s| s < 1e-9)
        && b.sd.is_some_and(|s| s < 1e-9)
        && a.mean
            .zip(b.mean)
            .is_some_and(|(x, y)| (x - y).abs() < 1e-9)
}

/// How the guardrails ended, saying so when one slipped within its tolerance
/// rather than calling it held.
fn guard_tail(guards: &[Guardrail]) -> String {
    let slipped: Vec<String> = guards
        .iter()
        .filter_map(|g| match (g.control, g.candidate) {
            (Some(c), Some(k)) if k < c => Some(format!("{} fell from {c:.2} to {k:.2}", g.name)),
            _ => None,
        })
        .collect();
    if slipped.is_empty() {
        ", and pass rate and mean score held.".into()
    } else {
        format!(
            ", but {}, within the tolerance of one case: look at what failed before trusting it.",
            slipped.join(" and ")
        )
    }
}

/// Other metrics that moved at p ≤ ALPHA, so a side effect is not missed.
fn secondary_moves(secondary: &[MetricComparison]) -> Option<String> {
    let moved: Vec<String> = secondary
        .iter()
        .filter(|c| c.p_value.is_some_and(|p| p <= ALPHA))
        .filter_map(|c| {
            let p = if deterministic(c) {
                "the same in every case".to_string()
            } else {
                format!("p={:.3}", c.p_value.unwrap_or(1.0))
            };
            c.delta_pct
                .map(|d| format!("{} {d:+.0}% ({p})", c.name))
        })
        .collect();
    (!moved.is_empty()).then(|| {
        format!(
            " Other metrics that moved: {}; they don't decide the verdict.",
            moved.join(", ")
        )
    })
}

/// Earlier attempts that already proved the same candidate commit: every extra
/// look at one change makes a chance "improved" more likely.
pub fn repeat_note(attempts: &[Attempt], head: &str) -> Option<String> {
    let seen: Vec<String> = attempts
        .iter()
        .filter(|a| {
            a.proof.as_ref().is_some_and(|p| p.candidate.commit == head)
                // a size can't come out "improved" by chance: no warning for it
                && a
                    .comparison
                    .as_ref()
                    .is_some_and(|c| c.candidate.n > 0 && !deterministic(c))
        })
        .map(|a| {
            let p = a
                .comparison
                .as_ref()
                .and_then(|c| c.p_value)
                .map_or(String::new(), |p| format!(", p={p:.3}"));
            let when = a.ended_at.as_deref().map_or(String::new(), |t| {
                format!(
                    " (ended {} UTC)",
                    t.get(..16).unwrap_or(t).replace('T', " ")
                )
            });
            a.number
                .map_or(format!("an earlier attempt{when}{p}"), |n| {
                    format!("attempt {n}{when}{p}")
                })
        })
        .collect();
    (!seen.is_empty()).then(|| {
        format!(
            " This is not the first proof of commit {}: {} proved it too. Each extra proof of the same change makes a chance \"improved\" more likely, so read a p-value near {ALPHA:.2} with care.",
            &head[..head.len().min(9)],
            seen.join("; ")
        )
    })
}

/// How big a change this sample could have shown: the minimum detectable
/// effect at p ≤ 0.10 two-sided with 80% power, normal approximation
/// (z 1.645 + 0.842), from the pooled spread. Says what "no change" rules out.
fn detectable(main: &MetricComparison) -> String {
    let (c, k) = (&main.control, &main.candidate);
    let (Some(sc), Some(sk)) = (c.sd, k.sd) else {
        return String::new();
    };
    let n = c.n.min(k.n) as f64;
    if n < 2.0 {
        return String::new();
    }
    if sc < 1e-9 && sk < 1e-9 {
        // a constant metric: nothing to size, and nothing the change touched
        return " Every case had the same value on each side, so these cases don't exercise the change: prove it on scenarios where it acts.".into();
    }
    let mde = 2.487 * ((sc * sc + sk * sk) / 2.0).sqrt() * (2.0 / n).sqrt();
    let rel = c
        .mean
        .filter(|m| m.abs() > 1e-9)
        .map_or(String::new(), |m| {
            format!(", {:.0}% of the control", mde / m.abs() * 100.0)
        });
    // the observed change, if smaller than that: how many cases would show it
    let more = match (c.mean, k.mean) {
        (Some(a), Some(b)) if (b - a).abs() > 1e-9 && (b - a).abs() < mde => {
            let pooled = ((sc * sc + sk * sk) / 2.0).sqrt();
            let need = (2.0 * (2.487 * pooled / (b - a).abs()).powi(2)).ceil();
            let next = if need > 100.0 {
                "more than a practical E2E proof: judge the change by review, or aim it where the effect is larger"
            } else {
                "raise proof.repetitions in Settings so that scenarios × repetitions reaches it, then retry the proof"
            };
            format!(
                " Showing the change this proof saw ({:+.2} per case) reliably would take about {need:.0} cases per side, {next}.",
                b - a
            )
        }
        _ => String::new(),
    };
    format!(
        " With n = {} per side and this spread, only a change of about {mde:.2} per case{rel} would reliably show; smaller effects can't be ruled out.{more}",
        n as u64
    )
}

/// Why a proof isn't worth running: the pattern shows in under 10% of the
/// CI cases of every scenario it would use.
pub fn rare_everywhere(rows: &[ScenarioProof]) -> Option<String> {
    let rare = !rows.is_empty()
        && rows
            .iter()
            .all(|r| r.baseline_rate.is_some_and(|x| x < 0.1));
    rare.then(|| {
        let each: Vec<String> = rows
            .iter()
            .map(|r| {
                format!(
                    "{} {:.0}% of {}",
                    r.scenario,
                    r.baseline_rate.unwrap_or(0.0) * 100.0,
                    r.baseline_cases
                )
            })
            .collect();
        format!(
            "Not proved, to save the E2E: the pattern shows in under 10% of the CI cases of every scenario the proof would use ({}), so the runs would very likely see no difference. Retry from the proof naming scenarios where it occurs, or judge the change by review.",
            each.join(", ")
        )
    })
}

/// Per proof scenario: how often the pattern occurred in the window's CI cases
/// (same matching as `pick_scenarios`) and how each side did. Sides may be empty.
pub fn scenario_rows(
    app: &App,
    scenarios: &[String],
    opp: Option<&Opportunity>,
    ctrl: &[Case],
    cand: &[Case],
) -> Vec<ScenarioProof> {
    let st = app.st();
    let cutoff = iso(now_secs() - st.cfg.ingest.days as i64 * 86_400);
    let sel = opp.map(|o| (o.kind, o.key.as_str()));
    let side = |cases: &[Case], sc: &str| {
        let mine: Vec<&Case> = cases.iter().filter(|c| c.scenario_id == sc).collect();
        let vals: Vec<f64> = mine.iter().filter_map(|c| case_metric(sel, c)).collect();
        SideCount {
            n: mine.len() as u64,
            passed: mine.iter().filter(|c| c.passed).count() as u64,
            mean: mean(&vals),
            values: vals,
        }
    };
    scenarios
        .iter()
        .map(|sc| {
            let ci: Vec<&CaseRec> = st
                .runs
                .values()
                .filter(|r| {
                    r.run.source == RunSource::Ci
                        && r.run.ingest_error.is_none()
                        && r.run.created_at >= cutoff
                })
                .flat_map(|r| &r.cases)
                .filter(|c| &c.case.scenario_id == sc)
                .collect();
            let hit = opp.map(|o| {
                let n = ci
                    .iter()
                    .filter(|c| {
                        c.hits
                            .iter()
                            .any(|h| opportunities::hit_matches(o.kind, &o.key, h))
                    })
                    .count();
                n as f64 / ci.len().max(1) as f64
            });
            let (control, candidate) = (side(ctrl, sc), side(cand, sc));
            let p_value = mann_whitney(&control.values, &candidate.values);
            let in_ci = side_stat(
                &ci.iter()
                    .filter_map(|c| case_metric(sel, &c.case))
                    .collect::<Vec<_>>(),
            );
            ScenarioProof {
                scenario: sc.clone(),
                baseline_rate: hit,
                baseline_cases: ci.len() as u64,
                control,
                candidate,
                p_value,
                ci_mean: in_ci.mean.filter(|_| opp.is_some()),
                ci_sd: in_ci.sd.filter(|_| opp.is_some()),
            }
        })
        .collect()
}

/// How often the pattern shows in CI in each of the opportunity's scenarios.
pub fn scenario_rates(app: &App, o: &Opportunity) -> Vec<ScenarioRate> {
    let reps = app.cfg().proof.repetitions;
    scenario_rows(app, &o.scenarios, Some(o), &[], &[])
        .into_iter()
        .map(|r| {
            let enough = r.baseline_cases >= 5;
            ScenarioRate {
                detectable_drop: power(std::slice::from_ref(&r), reps)
                    .map(|(mde, mean, _)| mde / mean),
                ci_mean: r.ci_mean.filter(|_| enough),
                ci_sd: r.ci_sd.filter(|_| enough),
                repetitions: reps,
                scenario: r.scenario,
                rate: r.baseline_rate,
                cases: r.baseline_cases,
            }
        })
        .collect()
}

/// Before a proof runs: from the metric's spread in the CI cases of these
/// scenarios, the smallest drop `reps` repetitions per scenario would reliably
/// show (p ≤ 0.10 two-sided, 80% power), the CI mean, and the cases per side
/// that showing the pattern gone entirely would take. Pooled across scenarios.
pub fn power(rows: &[ScenarioProof], reps: u64) -> Option<(f64, f64, f64)> {
    // a spread from fewer than 5 CI cases says nothing
    let known: Vec<(f64, f64)> = rows
        .iter()
        .filter(|r| r.baseline_cases >= 5)
        .filter_map(|r| r.ci_mean.zip(r.ci_sd))
        .collect();
    if known.is_empty() || reps == 0 {
        return None;
    }
    let k = known.len() as f64;
    let mean = known.iter().map(|x| x.0).sum::<f64>() / k;
    let sd = (known.iter().map(|x| x.1 * x.1).sum::<f64>() / k).sqrt();
    if mean <= 1e-9 {
        return None;
    }
    let n = reps as f64 * k;
    let mde = 2.487 * sd * (2.0 / n).sqrt();
    let full = (2.0 * (2.487 * sd / mean).powi(2)).ceil();
    Some((mde, mean, full))
}

/// Why a proof can't succeed before it runs: with the configured repetitions,
/// even the pattern gone entirely would not reliably show.
pub fn underpowered(rows: &[ScenarioProof], reps: u64, metric: &str) -> Option<String> {
    let (mde, mean, full) = power(rows, reps)?;
    let n = reps * rows.len() as u64;
    (mde >= mean).then(|| {
        format!(
            "Not proved, to save the E2E: in CI, {metric} varies so much in these scenarios (mean {mean:.2} per case) that with {n} cases per side even removing it entirely would not reliably show (the smallest drop this proof could show is {mde:.2}). That takes about {full:.0} cases per side: raise proof.repetitions and retry from the proof, or judge the change by review."
        )
    })
}

fn stored_cases(app: &App, s: &ProofSide) -> Vec<Case> {
    let st = app.st();
    s.gh_run_id
        .and_then(|i| st.runs.get(&i))
        .map(|rf| rf.cases.iter().map(|c| c.case.clone()).collect())
        .unwrap_or_default()
}

/// The reason of a proof whose cases all had one value on both sides.
pub fn flat_reason(main: &MetricComparison) -> String {
    format!(
        "{} was {:.2} in every case on both sides, so these cases don't exercise the change and the proof can't say whether it works. Prove it on scenarios where the pattern occurs, or judge the change by review.",
        main.name,
        main.control.mean.unwrap_or(0.0)
    )
}

/// Within every scenario, every case had one same value on both sides: the
/// pooled spread only comes from scenarios differing, not from the change.
pub fn flat_rows(rows: &[ScenarioProof]) -> bool {
    !rows.is_empty() && rows.iter().all(flat_row)
}

/// One value in every case of this scenario, on both sides: no signal here.
pub fn flat_row(r: &ScenarioProof) -> bool {
    let mut v = r.control.values.iter().chain(&r.candidate.values);
    !r.control.values.is_empty()
        && !r.candidate.values.is_empty()
        && v.next()
            .is_some_and(|first| v.all(|x| (x - first).abs() < 1e-9))
}

/// Each side has one value in every case and the two differ: a size, not a
/// sample, so a rank test adds nothing.
pub fn deterministic(c: &MetricComparison) -> bool {
    let still = |s: &SideStat| s.n >= 3 && s.sd.is_some_and(|x| x < 1e-9);
    still(&c.control)
        && still(&c.candidate)
        && c.control
            .mean
            .zip(c.candidate.mean)
            .is_some_and(|(x, y)| (x - y).abs() >= 1e-9)
}

/// What guardrails that never failed can rule out: with no failure in n
/// cases, only a regression failing about 3/n of cases (rule of three).
pub fn smoke_note(guards: &[Guardrail], n: u64) -> Option<String> {
    let pass = guards.iter().find(|g| g.name == "pass rate")?;
    (n > 0 && pass.ok && pass.candidate.is_some_and(|k| k >= 1.0 - 1e-9)).then(|| {
        format!(
            "The guardrails are a smoke check, not a measure of behavior: no failure in {n} candidate cases rules out only a regression that fails about {:.0}% of cases or more (rule of three). Judge behavior by the diff and its tests.",
            (300.0 / n as f64).min(100.0)
        )
    })
}

fn flat_rows_reason(name: &str, rows: &[ScenarioProof]) -> String {
    let each: Vec<String> = rows
        .iter()
        .map(|r| format!("{} {:.2}", r.scenario, r.control.values[0]))
        .collect();
    format!(
        "{name} had one value per scenario in every case on both sides ({}), so these cases don't exercise the change and the proof can't say whether it works. Prove it on scenarios where the pattern occurs, or judge the change by review.",
        each.join(", ")
    )
}

/// The targeted scenario a fix froze, when it is ready to prove on.
pub fn ready_spec(t: Option<&TargetedScenario>) -> Option<(&TargetedScenario, &Value)> {
    let t = t.filter(|t| t.status == "ready")?;
    Some((t, t.spec.as_ref()?))
}

/// The targeted scenario has no CI history: its row's baseline is the probe.
pub fn probe_row(rows: &mut [ScenarioProof], t: Option<&TargetedScenario>) {
    let Some(p) = t.and_then(|t| t.probe.as_ref()) else {
        return;
    };
    for r in rows
        .iter_mut()
        .filter(|r| r.scenario == crate::spec::SCENARIO_ID)
    {
        r.baseline_rate = p.rate;
        r.baseline_cases = p.values.len() as u64;
        r.ci_mean = p.mean;
        r.ci_sd = p.sd;
    }
}

/// With a targeted scenario the verdict reads its cases alone, at the
/// repetitions the probe asked for; the CI scenarios beside it are guardrails:
/// pass rate and mean score over every case. Pooling them into the metric
/// would dilute the one place the pattern reliably shows.
pub fn compare_targeted(
    opp: Option<(Kind, &str, &str, &str)>,
    ctrl: &[&Case],
    cand: &[&Case],
    repetitions: usize,
    complete: bool,
) -> Outcome {
    fn only<'a>(cases: &[&'a Case]) -> Vec<&'a Case> {
        cases
            .iter()
            .copied()
            .filter(|c| c.scenario_id == crate::spec::SCENARIO_ID)
            .collect()
    }
    let mut out = compare(opp, &only(ctrl), &only(cand), repetitions, complete);
    out.guardrails = compare(opp, ctrl, cand, 0, complete).guardrails;
    if out.verdict != Verdict::Inconclusive
        && let Some(g) = out.guardrails.iter().find(|g| !g.ok)
    {
        out.verdict = Verdict::Regression;
        out.reason = format!(
            "Guardrail \"{}\" got worse over the targeted scenario and the CI scenarios beside it ({:.2} to {:.2}).",
            g.name,
            g.control.unwrap_or(0.0),
            g.candidate.unwrap_or(0.0)
        );
    }
    out
}

/// Fill what an older stored proof lacks, for serving only: the rule, the
/// sd/values, the by-scenario rows and the reason's tail (criteria that moved,
/// earlier proofs of the same commit). A no_change whose cases never varied is
/// served as inconclusive, as a new proof would decide it; guardrails stay as stored.
pub fn refresh(app: &App, fix: &mut Fix, opp: Option<&Opportunity>, attempts: &[Attempt]) {
    let Some(p) = fix.proof.as_mut() else { return };
    if p.rule.is_empty() {
        let name = p
            .comparison
            .as_ref()
            .map(|c| c.name.clone())
            .or_else(|| opp.map(|o| o.metric.name.clone()))
            .unwrap_or_else(|| "tokens".into());
        p.rule = rule(&name);
    }
    let (ctrl, cand) = (
        stored_cases(app, &p.control),
        stored_cases(app, &p.candidate),
    );
    if ctrl.is_empty() && cand.is_empty() {
        return;
    }
    if p.by_scenario.iter().all(|r| {
        (r.control.n == 0 && r.candidate.n == 0)
            || (r.control.values.is_empty() && r.control.mean.is_some())
    }) {
        p.by_scenario = scenario_rows(app, &p.scenarios, opp, &ctrl, &cand);
        probe_row(&mut p.by_scenario, fix.targeted.as_ref());
    }
    if p.comparison
        .as_ref()
        .is_some_and(|c| c.control.values.is_empty() && c.control.n > 0)
    {
        let metric = opp.map(|o| {
            (
                o.kind,
                o.key.as_str(),
                o.metric.name.as_str(),
                o.metric.unit.as_str(),
            )
        });
        let (cr, kr): (Vec<&Case>, Vec<&Case>) = (ctrl.iter().collect(), cand.iter().collect());
        let out = compare(metric, &cr, &kr, 0, true);
        p.comparison = Some(out.comparison);
        p.secondary = out.secondary;
    }
    let Some(r) = fix.verdict_reason.as_mut() else {
        return;
    };
    // the tail is derived again from the cases, so older wording goes
    for mark in [" Criteria that moved", " This is not the first proof"] {
        if let Some(i) = r.find(mark) {
            r.truncate(i);
        }
    }
    if fix.verdict == Some(Verdict::NoChange)
        && let Some(c) = p.comparison.as_ref()
    {
        if flat(c) {
            fix.verdict = Some(Verdict::Inconclusive);
            *r = flat_reason(c);
        } else if flat_rows(&p.by_scenario) {
            fix.verdict = Some(Verdict::Inconclusive);
            *r = flat_rows_reason(&c.name, &p.by_scenario);
        } else {
            if let Some(d) = c.delta_pct.filter(|d| *d >= 10.0)
                && !r.contains("leaned the wrong way")
            {
                r.push_str(&format!(
                    " The candidate leaned the wrong way ({d:+.0}%), not significantly."
                ));
            }
            if !r.contains("would reliably show") && !r.contains("don't exercise the change") {
                // proofs from before a no_change said what it could have detected
                r.push_str(&detectable(c));
            }
        }
    }
    if fix.verdict != Some(Verdict::Inconclusive)
        && !r.contains("Other metrics that moved")
        && let Some(t) = secondary_moves(&p.secondary)
    {
        r.push_str(&t);
    }
    if let Some(t) = criteria_moves(&ctrl, &cand) {
        r.push_str(&t);
    }
    if let Some(t) = repeat_note(attempts, &p.candidate.commit) {
        r.push_str(&t);
    }
}

// ---------- orchestration ----------

/// Whether a changed path can change what a worker builds: tests, benches,
/// examples and docs can't. Pinning a worker for those alone only adds risk
/// (a pinned provider clashes with the one harness-e2e adds for the model).
pub fn affects_build(path: &str) -> bool {
    let second = path.split('/').nth(1).unwrap_or("");
    !matches!(second, "tests" | "benches" | "examples") && !path.ends_with(".md")
}

/// The worker dirs to build from each side's commit, and the changed ones left
/// as released: the model's own provider, which harness-e2e adds as a package
/// and refuses to see pinned.
pub(crate) fn dirs_touched(rec: &FixRec, model: &str) -> (Vec<String>, Vec<String>) {
    let wt = rec.fix.worktree.clone().unwrap_or_default();
    let own_provider = format!("provider-{}", model.split('/').next().unwrap_or(model));
    let (mut dirs, mut skipped) = (vec!["harness".to_string()], vec![]);
    // a lockfile alone doesn't pin a worker: a change in a shared crate
    // touches every lockfile, and pinning adds the worker to the stack
    let code = |p: &&String| affects_build(p) && !p.ends_with("Cargo.lock");
    for p in rec.fix.changed_paths.iter().filter(code) {
        if let Some((top, _)) = p.split_once('/')
            && !dirs.iter().chain(&skipped).any(|d| d == top)
            && std::path::Path::new(&wt)
                .join(top)
                .join("Cargo.toml")
                .exists()
        {
            if top == own_provider {
                skipped.push(top.to_string());
            } else {
                dirs.push(top.to_string());
            }
        }
    }
    (dirs, skipped)
}

/// The stack to dispatch: the one chosen when the proof started (older proofs: the configured one).
pub(crate) fn stack_name(p: &Proof, cfg: &Config) -> String {
    if p.stack.is_empty() {
        cfg.proof.stack.clone()
    } else {
        p.stack.clone()
    }
}

/// The CI stack of a scenario: its most common suite if `stacks/<suite>.yaml`
/// exists, else the part of the suite name before the first '-' if that exists,
/// else the default. Ties break alphabetically.
pub fn stack_for(suites: &[&str], available: &BTreeSet<String>, default: &str) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for s in suites {
        *counts.entry(s).or_default() += 1;
    }
    let top = counts
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(s, _)| *s);
    let Some(suite) = top else {
        return default.to_string();
    };
    let prefix = suite.split('-').next().unwrap_or(suite);
    [suite, prefix]
        .into_iter()
        .find(|c| available.contains(*c))
        .map_or_else(|| default.to_string(), str::to_string)
}

/// Keep, in rank order, the scenarios that share the top-ranked one's stack.
pub fn keep_one_stack(ranked: &[(String, String)], max: usize) -> (String, Vec<String>) {
    let Some(stack) = ranked.first().map(|r| r.1.clone()) else {
        return (String::new(), vec![]);
    };
    let kept = ranked
        .iter()
        .filter(|r| r.1 == stack)
        .take(max.max(1))
        .map(|r| r.0.clone())
        .collect();
    (stack, kept)
}

/// The scenarios to prove and the stack they share.
async fn scenarios_for(app: &App, cfg: &Config, rec: &FixRec) -> R<(Vec<String>, String)> {
    if let Some(o) = &rec.opp
        && !o.scenarios.is_empty()
    {
        let listing = gh::api_json(
            &app.gh_bin,
            &format!("repos/{}/contents/stacks", cfg.e2e_repo),
            &[],
        )
        .await
        .unwrap_or(Value::Null);
        let available: BTreeSet<String> = listing
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                f["name"]
                    .as_str()?
                    .strip_suffix(".yaml")
                    .map(str::to_string)
            })
            .collect();
        return Ok(pick_scenarios(
            app,
            o,
            cfg.proof.max_scenarios as usize,
            &available,
            &cfg.proof.stack,
            &rec.fix.requested_scenarios,
        ));
    }
    let plan: Value = serde_json::from_str(
        &gh::raw_file(&app.gh_bin, &cfg.e2e_repo, "config/test-plan.json").await?,
    )?;
    let found = plan["suites"]
        .as_array()
        .and_then(|s| s.iter().find(|s| s["id"] == "pr"))
        .and_then(|s| s["scenarios"].as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if found.is_empty() {
        Err(ApiError::new(
            "proof",
            "suite `pr` not found in test-plan.json",
        ))
    } else {
        Ok((found, cfg.proof.stack.clone()))
    }
}

/// The opportunity's scenarios where the pattern is most frequent, cheaper
/// ones first among equals, so a proof measures the pattern without running
/// every heavy case it was seen in.
fn pick_scenarios(
    app: &App,
    o: &Opportunity,
    max: usize,
    available: &BTreeSet<String>,
    default: &str,
    requested: &[String],
) -> (Vec<String>, String) {
    let st = app.st();
    let mut ranked: Vec<(String, f64, f64, String)> = o
        .scenarios
        .iter()
        .map(|sc| {
            let (mut total, mut hit, mut cost, mut priced) = (0u32, 0u32, 0.0, 0u32);
            let mut suites: Vec<&str> = vec![];
            for (r, c) in st
                .runs
                .values()
                .filter(|r| r.run.source == RunSource::Ci)
                .flat_map(|r| r.cases.iter().map(move |c| (r, c)))
                .filter(|(_, c)| &c.case.scenario_id == sc)
            {
                suites.push(&r.run.suite);
                total += 1;
                if c.hits
                    .iter()
                    .any(|h| opportunities::hit_matches(o.kind, &o.key, h))
                {
                    hit += 1;
                }
                if let Some(usd) = c.case.metrics.cost_usd {
                    cost += usd;
                    priced += 1;
                }
            }
            let rate = hit as f64 / total.max(1) as f64;
            let mean_cost = if priced > 0 {
                cost / priced as f64
            } else {
                f64::MAX
            };
            (
                sc.clone(),
                rate,
                mean_cost,
                stack_for(&suites, available, default),
            )
        })
        .collect();
    // ponytail: rate bucketed to 10% so cost breaks near-ties; a real cost model if proofs get expensive
    ranked.sort_by(|a, b| {
        ((b.1 * 10.0).round())
            .total_cmp(&(a.1 * 10.0).round())
            .then(a.2.total_cmp(&b.2))
    });
    // named scenarios (by Claude Code or the user) go first, in their order,
    // as long as they are the opportunity's
    let named: Vec<_> = requested
        .iter()
        .filter_map(|n| ranked.iter().find(|r| &r.0 == n).cloned())
        .collect();
    if !named.is_empty() {
        ranked = named;
    }
    let pairs: Vec<(String, String)> = ranked.into_iter().map(|r| (r.0, r.3)).collect();
    let (stack, kept) = keep_one_stack(&pairs, max);
    (
        kept,
        if stack.is_empty() {
            default.to_string()
        } else {
            stack
        },
    )
}

/// The first error line of a failed run's log (`gh run view --log-failed`).
pub(crate) async fn run_failure(app: &App, cfg: &Config, run: u64) -> String {
    let log = gh::gh(
        &app.gh_bin,
        &[
            "run",
            "view",
            &run.to_string(),
            "-R",
            &cfg.e2e_repo,
            "--log-failed",
        ],
    )
    .await
    .unwrap_or_default();
    let line = log
        .lines()
        .find(|l| l.contains("[FAIL]"))
        .or_else(|| {
            log.lines()
                .find(|l| l.contains("Error:") || l.contains("error:"))
        })
        .or_else(|| {
            log.lines().find(|l| {
                l.contains("##[error]") && !l.contains("Process completed with exit code")
            })
        })
        .or_else(|| log.lines().find(|l| l.contains("##[error]")))
        .map(|l| {
            // "<job>\t<step>\t<timestamp> <message>"
            let msg = l.rsplit('\t').next().unwrap_or(l);
            let msg = msg
                .split_once(' ')
                .filter(|(t, _)| t.ends_with('Z'))
                .map_or(msg, |(_, m)| m);
            msg.trim().trim_start_matches("##[error]").to_string()
        });
    if let Some(l) = line {
        return crate::measure::truncate(&l, 200);
    }
    // a job refused before its first step (an environment's protection
    // rules) leaves no log, only an annotation on its check run
    let jobs = gh::api_json(
        &app.gh_bin,
        &format!("repos/{}/actions/runs/{run}/jobs", cfg.e2e_repo),
        &[],
    )
    .await
    .unwrap_or(Value::Null);
    let failed = jobs["jobs"]
        .as_array()
        .and_then(|j| j.iter().find(|j| j["conclusion"] == "failure"))
        .and_then(|j| j["id"].as_u64());
    if let Some(id) = failed {
        let notes = gh::api_json(
            &app.gh_bin,
            &format!("repos/{}/check-runs/{id}/annotations", cfg.e2e_repo),
            &[],
        )
        .await
        .unwrap_or(Value::Null);
        if let Some(m) = notes
            .as_array()
            .and_then(|a| a.iter().find_map(|n| n["message"].as_str()))
        {
            return crate::measure::truncate(m, 200);
        }
    }
    "the run failed; its log has no error line".into()
}

fn new_side(request: String, commit: String) -> ProofSide {
    ProofSide {
        request,
        commit,
        gh_run_id: None,
        url: None,
        status: "dispatching".into(),
        conclusion: None,
        cases: 0,
        failure: None,
        stack: None,
        e2e_sha: None,
    }
}

fn side_mut(p: &mut Proof, side: Side) -> &mut ProofSide {
    if side == Side::Control {
        &mut p.control
    } else {
        &mut p.candidate
    }
}

pub(crate) fn found_run<'a>(runs: &'a [GhRun], request: &str, since: &str) -> Option<&'a GhRun> {
    let suffix = format!(" · {request}");
    runs.iter()
        .filter(|r| r.display_title.ends_with(&suffix) && r.created_at.as_str() >= since)
        .max_by_key(|r| r.database_id)
}

/// Dispatch what is not dispatched yet, wait for both runs, ingest them and
/// compare. Resumable: every step reads what the fix file already holds.
pub async fn prove(app: &Arc<App>, id: &str) -> Result<(), Stop> {
    let cfg = app.cfg();
    let mut rec = app.fix_rec(id)?;
    if rec.fix.proof.is_none() {
        let base = rec
            .fix
            .base_sha
            .clone()
            .ok_or_else(|| Stop::Failed("no base commit recorded".into()))?;
        let head = rec
            .fix
            .commits
            .last()
            .map(|c| c.sha.clone())
            .ok_or_else(|| Stop::Failed("no commit to prove".into()))?;
        let (mut scenarios, stack) = scenarios_for(app, &cfg, &rec).await?;
        let from_ci = stack != cfg.proof.stack;
        let attempt = rec.attempt.max(1);
        let targeted = ready_spec(rec.spec.as_ref());
        let mut repetitions = cfg.proof.repetitions;
        if let Some((t, _)) = targeted {
            // the targeted scenario carries the metric; one or two CI
            // scenarios ride along as guardrails
            let guards = (cfg.proof.max_scenarios as usize)
                .saturating_sub(1)
                .clamp(1, 2);
            scenarios.truncate(guards);
            scenarios.insert(0, crate::spec::SCENARIO_ID.to_string());
            repetitions = t
                .probe
                .as_ref()
                .and_then(|p| p.repetitions_needed)
                .unwrap_or(crate::spec::PROBE_REPETITIONS)
                .clamp(
                    crate::spec::PROBE_REPETITIONS,
                    crate::spec::MAX_PROOF_REPETITIONS,
                );
        }
        let mut proof = Proof {
            rule: rule(
                rec.opp
                    .as_ref()
                    .map_or("tokens", |o| o.metric.name.as_str()),
            ),
            suite_id: format!("eval-{id}"),
            stack: stack.clone(),
            scenarios,
            repetitions,
            model: cfg.proof.model.clone(),
            control: new_side(request(id, attempt, Side::Control), base),
            candidate: new_side(request(id, attempt, Side::Candidate), head),
            comparison: None,
            secondary: vec![],
            guardrails: vec![],
            by_scenario: vec![],
            cost_usd: None,
        };
        if !rec.fix.requested_scenarios.is_empty() {
            let left: Vec<&str> = rec
                .fix
                .requested_scenarios
                .iter()
                .filter(|n| !proof.scenarios.contains(n))
                .map(String::as_str)
                .collect();
            proof.rule += &format!(
                " Scenarios named by {}: {}{}.",
                rec.fix.requested_by.as_deref().unwrap_or("someone"),
                rec.fix.requested_scenarios.join(", "),
                if left.is_empty() {
                    String::new()
                } else {
                    format!(
                        " ({} left out: not among the opportunity's scenarios, past proof.max_scenarios, or on another stack)",
                        left.join(", ")
                    )
                }
            );
        }
        let (pinned, skipped) = dirs_touched(&rec, &proof.model);
        proof.rule = format!(
            "{} Both sides run on stacks/{stack}.yaml{}, with {} built from each side's commit{}.",
            proof.rule,
            if from_ci {
                ", the stack CI uses for these scenarios"
            } else {
                ""
            },
            pinned.join(", "),
            if skipped.is_empty() {
                String::new()
            } else {
                format!(
                    "; {} changed too but runs as released, because harness-e2e adds the model's provider itself",
                    skipped.join(", ")
                )
            }
        );
        proof.by_scenario = scenario_rows(app, &proof.scenarios, rec.opp.as_ref(), &[], &[]);
        probe_row(&mut proof.by_scenario, rec.spec.as_ref());
        // a proof where the pattern is rare everywhere can't show the change:
        // don't spend it unless the user named those scenarios knowingly
        let metric = rec
            .opp
            .as_ref()
            .map_or("tokens", |o| o.metric.name.as_str());
        if let Some((t, spec)) = targeted {
            let p = t.probe.clone().unwrap_or_default();
            proof.rule += &format!(
                " The metric is read on the targeted scenario {} alone (`{}`, {}): written before the fix by a separate session from the opportunity's evidence, and probed on the control, where {metric} was {:.2} per case (sd {:.2}, {} cases), so {repetitions} repetitions per side can show it halved. {} run beside it as guardrails: pass rate and mean score over every case.",
                crate::spec::SCENARIO_ID,
                spec["id"].as_str().unwrap_or("?"),
                t.sha256.as_deref().unwrap_or("?"),
                p.mean.unwrap_or(0.0),
                p.sd.unwrap_or(0.0),
                p.values.len(),
                proof.scenarios[1..].join(", "),
            );
        } else if let Some(why) = rare_everywhere(&proof.by_scenario)
            .filter(|_| rec.fix.requested_by.as_deref() != Some("you"))
            .or_else(|| underpowered(&proof.by_scenario, proof.repetitions, metric))
        {
            for s in [&mut proof.control, &mut proof.candidate] {
                s.status = "not dispatched".into();
            }
            app.update_fix(id, |r| {
                r.fix.proof = Some(proof);
                r.fix.verdict = Some(Verdict::Inconclusive);
                r.fix.verdict_reason = Some(why);
            })?;
            return Ok(());
        }
        if targeted.is_none()
            && let Some((mde, mean, _)) = power(&proof.by_scenario, proof.repetitions)
        {
            proof.rule += &if mde < 1e-9 {
                // no spread in CI: a size, where any drop shows
                " Before the runs, from CI: the metric is the same in every CI case of these scenarios, so any drop shows.".to_string()
            } else {
                format!(
                    " Before the runs, from the CI spread: this proof can reliably show a drop of about {mde:.2} per case ({:.0}% of the CI mean) or more.",
                    mde / mean * 100.0
                )
            };
        }
        app.update_fix(id, |r| r.fix.proof = Some(proof))?;
        rec = app.fix_rec(id)?;
    }
    let dispatched = rec
        .fix
        .proof
        .as_ref()
        .is_some_and(|p| p.control.gh_run_id.is_some() && p.candidate.gh_run_id.is_some());
    set_stage(
        app,
        id,
        FixStatus::Proving,
        if dispatched {
            "Waiting for the E2E runs on GitHub."
        } else {
            "Dispatching the control and candidate E2E runs on GitHub."
        },
    )?;

    // Dispatch each side that has no run yet (a run may exist if we crashed mid-dispatch).
    let proof = rec
        .fix
        .proof
        .clone()
        .ok_or_else(|| Stop::Failed("proof missing".into()))?;
    let since = rec.fix.created_at.clone();
    let mut stack_yaml: Option<String> = None;
    for side in [Side::Control, Side::Candidate] {
        let s = if side == Side::Control {
            &proof.control
        } else {
            &proof.candidate
        };
        if s.gh_run_id.is_some() || s.status != "dispatching" {
            continue;
        }
        let runs = ingest::list_runs(app, &cfg, &["--limit", "100"]).await?;
        let mut dispatched = None;
        if found_run(&runs, &s.request, &since).is_none() {
            let yaml = match &stack_yaml {
                Some(y) => y.clone(),
                None => {
                    let y = gh::raw_file(
                        &app.gh_bin,
                        &cfg.e2e_repo,
                        &format!("stacks/{}.yaml", stack_name(&proof, &cfg)),
                    )
                    .await?;
                    stack_yaml = Some(y.clone());
                    y
                }
            };
            let mut stack = pin_stack(
                &yaml,
                &cfg.workers_repo,
                &s.commit,
                &dirs_touched(&rec, &proof.model).0,
            )?;
            let suite = match ready_spec(rec.spec.as_ref()).filter(|_| {
                proof.scenarios.first().map(String::as_str) == Some(crate::spec::SCENARIO_ID)
            }) {
                Some((_, spec)) => {
                    stack = crate::spec::pin_runner(&stack, &cfg.proof.spec_runner_commit)?;
                    let mut s = crate::spec::suite(
                        id,
                        spec,
                        &proof.scenarios[1..],
                        proof.repetitions,
                        &rec.fix.objective,
                    );
                    s["label"] = json!(format!("eval proof {id}"));
                    s
                }
                None => suite_json(
                    id,
                    &proof.scenarios,
                    proof.repetitions,
                    &format!("eval proof {id}"),
                    &rec.fix.objective,
                ),
            }
            .to_string();
            dispatched = Some(stack.clone());
            let args = crate::spec::dispatch_args(&cfg, &suite, &stack, &s.request);
            gh::gh(
                &app.gh_bin,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
            .await?;
        }
        app.update_fix(id, |r| {
            if let Some(p) = r.fix.proof.as_mut() {
                side_mut(p, side).status = "queued".into();
            }
        })?;
        if let Some(y) = dispatched {
            app.update_fix(id, |r| {
                if let Some(p) = r.fix.proof.as_mut() {
                    side_mut(p, side).stack = Some(y);
                }
            })?;
        }
    }

    // Wait for both, ingest as they complete.
    let started = Instant::now();
    let mut tries: HashMap<u64, u32> = HashMap::new();
    loop {
        check_cancel(app, id)?;
        let proof = app
            .fix_rec(id)?
            .fix
            .proof
            .ok_or_else(|| Stop::Failed("proof missing".into()))?;
        let runs = ingest::list_runs(app, &cfg, &["--limit", "100"]).await?;
        for side in [Side::Control, Side::Candidate] {
            let s = if side == Side::Control {
                proof.control.clone()
            } else {
                proof.candidate.clone()
            };
            if s.status == "not_found" || (s.status == "completed" && s.cases > 0) {
                continue;
            }
            let Some(g) = found_run(&runs, &s.request, &since) else {
                if started.elapsed() > NOT_FOUND_AFTER {
                    app.update_fix(id, |r| {
                        if let Some(p) = r.fix.proof.as_mut() {
                            side_mut(p, side).status = "not_found".into();
                        }
                    })?;
                }
                continue;
            };
            let status = match g.status.as_deref() {
                Some("completed") => "completed",
                Some("in_progress") => "in_progress",
                _ => "queued",
            };
            let mut cases = s.cases;
            let mut failure = s.failure.clone();
            if status == "completed" {
                let n = tries.entry(g.database_id).or_default();
                if *n < 3 {
                    *n += 1;
                    let tag = ProofTag {
                        fix_id: id.to_string(),
                        side,
                    };
                    let rf = ingest::read_run(app, &cfg, g, Some(tag), None).await?;
                    cases = rf.cases.len() as u64;
                    let failed = rf.run.ingest_error.is_some();
                    app.save_run(rf)?;
                    if failed {
                        cases = 0;
                    }
                    if cases == 0 && g.conclusion.as_deref() != Some("success") {
                        // It died before any case: say why once, and stop retrying.
                        *n = 3;
                        failure = Some(run_failure(app, &cfg, g.database_id).await);
                    }
                }
            }
            let e2e_sha = g.head_sha.clone();
            let (run_id, url, conclusion) = (
                g.database_id,
                format!(
                    "https://github.com/{}/actions/runs/{}",
                    cfg.e2e_repo, g.database_id
                ),
                g.conclusion.clone(),
            );
            app.update_fix(id, |r| {
                if let Some(p) = r.fix.proof.as_mut() {
                    let s = side_mut(p, side);
                    s.gh_run_id = Some(run_id);
                    s.url = Some(url);
                    s.status = status.into();
                    s.conclusion = conclusion;
                    s.cases = cases;
                    s.failure = failure;
                    if e2e_sha.is_some() {
                        s.e2e_sha = e2e_sha;
                    }
                }
            })?;
        }
        let p = app
            .fix_rec(id)?
            .fix
            .proof
            .ok_or_else(|| Stop::Failed("proof missing".into()))?;
        let done = |s: &ProofSide| {
            s.status == "not_found"
                || (s.status == "completed"
                    && (s.cases > 0
                        || s.gh_run_id
                            .is_some_and(|i| tries.get(&i).copied().unwrap_or(0) >= 3)))
        };
        let word = |s: &ProofSide| {
            match s.status.as_str() {
                "dispatching" => "being dispatched",
                "queued" => "queued",
                "in_progress" => "running",
                "completed" if s.failure.is_some() => "failed",
                "completed" => "finished",
                "not_found" => "not found",
                other => other,
            }
            .to_string()
        };
        let detail = format!(
            "Waiting for the E2E runs on GitHub: control {}, candidate {}.",
            word(&p.control),
            word(&p.candidate)
        );
        set_stage(app, id, FixStatus::Proving, &detail)?;
        if done(&p.control) && done(&p.candidate) {
            break;
        }
        tokio::time::sleep(app.poll).await;
    }

    set_stage(
        app,
        id,
        FixStatus::Comparing,
        "Comparing control and candidate.",
    )?;
    let rec = app.fix_rec(id)?;
    let p = rec
        .fix
        .proof
        .clone()
        .ok_or_else(|| Stop::Failed("proof missing".into()))?;
    let cases_of = |s: &ProofSide| -> Vec<Case> {
        let st = app.st();
        s.gh_run_id
            .and_then(|i| st.runs.get(&i))
            .map(|rf| rf.cases.iter().map(|c| c.case.clone()).collect())
            .unwrap_or_default()
    };
    let (ctrl, cand) = (cases_of(&p.control), cases_of(&p.candidate));
    let complete = [&p.control, &p.candidate]
        .iter()
        .all(|s| s.status == "completed");
    let expected = p.scenarios.len() * p.repetitions as usize;
    let metric = rec.opp.as_ref().map(|o| {
        (
            o.kind,
            o.key.as_str(),
            o.metric.name.as_str(),
            o.metric.unit.as_str(),
        )
    });
    let (cr, kr): (Vec<&Case>, Vec<&Case>) = (ctrl.iter().collect(), cand.iter().collect());
    let targeted = p.scenarios.first().map(String::as_str) == Some(crate::spec::SCENARIO_ID)
        && ready_spec(rec.spec.as_ref()).is_some();
    let mut out = if targeted {
        compare_targeted(metric, &cr, &kr, p.repetitions as usize, complete)
    } else {
        compare(metric, &cr, &kr, expected, complete)
    };
    let mut rows = scenario_rows(app, &p.scenarios, rec.opp.as_ref(), &ctrl, &cand);
    probe_row(&mut rows, rec.spec.as_ref());
    if !targeted && out.verdict == Verdict::NoChange && flat_rows(&rows) {
        out.verdict = Verdict::Inconclusive;
        out.reason = flat_rows_reason(&out.comparison.name, &rows);
    }
    let failures: Vec<String> = [("control", &p.control), ("candidate", &p.candidate)]
        .iter()
        .filter_map(|(n, s)| {
            s.failure
                .as_ref()
                .map(|f| format!("the {n} run failed before any case ran: {f}"))
        })
        .collect();
    if out.verdict == Verdict::Inconclusive && !failures.is_empty() {
        out.reason = match (&p.control.failure, &p.candidate.failure) {
            (Some(a), Some(b)) if a == b => format!(
                "Both runs failed before any case ran, the control on the base commit too, so the cause is the E2E setup, not the change: {a}. Retry the proof once that is fixed."
            ),
            _ => {
                let mut r = failures.join("; ");
                r[..1].make_ascii_uppercase();
                format!("{r}. Retry the proof once that is fixed.")
            }
        };
    }
    if let Some(t) = scenario_split(&rows) {
        out.reason += &t;
    }
    if let Some(t) = criteria_moves(&ctrl, &cand) {
        out.reason += &t;
    }
    if let Some(t) = repeat_note(&rec.attempts, &p.candidate.commit) {
        out.reason += &t;
    }
    let known: Vec<f64> = ctrl
        .iter()
        .chain(cand.iter())
        .filter_map(|c| c.metrics.cost_usd)
        .collect();
    app.update_fix(id, |r| {
        if let Some(pr) = r.fix.proof.as_mut() {
            pr.comparison = Some(out.comparison);
            pr.secondary = out.secondary;
            pr.guardrails = out.guardrails;
            pr.by_scenario = rows;
            pr.cost_usd = (!known.is_empty()).then(|| known.iter().sum());
        }
        r.fix.verdict = Some(out.verdict);
        r.fix.verdict_reason = Some(out.reason);
    })?;
    Ok(())
}

/// Criteria that fail more (or less) often in the candidate, per scenario:
/// where a score or guardrail change comes from. Biggest moves first, at most 3.
fn criteria_moves(ctrl: &[Case], cand: &[Case]) -> Option<String> {
    type Fails = BTreeMap<(String, String), (usize, Option<String>)>;
    let fails = |cases: &[Case]| {
        let mut m = Fails::new();
        for c in cases {
            for k in &c.criteria {
                let e = m.entry((c.scenario_id.clone(), k.id.clone())).or_default();
                if k.outcome != "passed" {
                    e.0 += 1;
                    e.1.get_or_insert_with(|| k.summary.clone());
                }
            }
        }
        m
    };
    let n = |cases: &[Case], sc: &str| cases.iter().filter(|c| c.scenario_id == sc).count();
    let (a, b) = (fails(ctrl), fails(cand));
    let keys: BTreeSet<&(String, String)> = a.keys().chain(b.keys()).collect();
    let mut moves: Vec<(usize, String)> = keys
        .into_iter()
        .filter_map(|key| {
            let (fa, fb) = (a.get(key).map_or(0, |e| e.0), b.get(key).map_or(0, |e| e.0));
            if fa == fb {
                return None;
            }
            let side = if fb > fa { &b } else { &a };
            // a summary is "probe: value; probe: value": keep every probe's
            // name; raw JSON evidence says nothing in one line, so it is left out
            let example = side
                .get(key)
                .and_then(|e| e.1.as_deref())
                .filter(|s| !s.trim_start().starts_with(['{', '[']))
                .map_or(String::new(), |s| {
                    let t = s
                        .split("; ")
                        .map(|p| match p.split_once(": ") {
                            // a probe whose value is JSON: its name says enough
                            Some((name, v)) if v.trim_start().starts_with(['{', '[']) => {
                                name.to_string()
                            }
                            _ => crate::measure::truncate(p, 80),
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!(" ({t})")
                });
            Some((
                fa.abs_diff(fb),
                format!(
                    "`{}` in {} failed in {fb} of {} candidate and {fa} of {} control cases{example}",
                    key.1,
                    key.0,
                    n(cand, &key.0),
                    n(ctrl, &key.0)
                ),
            ))
        })
        .collect();
    moves.sort_by_key(|m| std::cmp::Reverse(m.0));
    moves.truncate(3);
    (!moves.is_empty()).then(|| {
        format!(
            " Criteria that moved (exploratory: many criteria are compared, so one can move by chance): {}.",
            moves
                .into_iter()
                .map(|m| m.1)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

/// The aggregate hides scenarios that moved in opposite directions: say so.
fn scenario_split(rows: &[ScenarioProof]) -> Option<String> {
    let moved = |dir: f64| -> Vec<String> {
        rows.iter()
            .filter_map(|r| {
                let (c, k) = (r.control.mean?, r.candidate.mean?);
                let d = (k - c) / c.abs().max(1e-9);
                (d * dir >= 0.10).then(|| format!("{} ({c:.1} to {k:.1})", r.scenario))
            })
            .collect()
    };
    let (down, up) = (moved(-1.0), moved(1.0));
    (!down.is_empty() && !up.is_empty()).then(|| {
        format!(
            " By scenario it moved in opposite directions: down in {}; up in {}.",
            down.join(", "),
            up.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_that_change_a_build_pin_a_worker() {
        assert!(affects_build("ide/src/lib.rs") && affects_build("llm-router/Cargo.toml"));
        assert!(!affects_build(
            "provider-deepseek/tests/golden/schemas/x.json"
        ));
        assert!(!affects_build("harness/benches/b.rs") && !affects_build("ide/README.md"));
    }

    #[test]
    fn no_change_says_what_it_could_detect() {
        let side = |mean: f64, sd: f64| SideStat {
            mean: Some(mean),
            n: 10,
            sd: Some(sd),
            values: vec![],
        };
        let m = MetricComparison {
            name: "x".into(),
            unit: "chars/case".into(),
            control: side(383.0, 241.35),
            candidate: side(362.8, 434.07),
            delta_pct: Some(-5.3),
            p_value: Some(0.51),
            test: "Mann-Whitney U, two-sided".into(),
        };
        let t = detectable(&m);
        // pooled sd ≈ 351.2 → 2.487 · 351.2 · √0.2 ≈ 390.6, ≈ 102% of 383
        assert!(
            t.contains("about 390.6") && t.contains("102% of the control"),
            "{t}"
        );
        let flat = MetricComparison {
            control: side(1.0, 0.0),
            candidate: side(1.0, 0.0),
            ..m.clone()
        };
        assert!(detectable(&flat).contains("don't exercise the change"));
        // 2 · (2.487 · 351.2 / 20.2)² ≈ 3739.6 → 3740
        assert!(
            t.contains("(-20.20 per case)")
                && t.contains("about 3740 cases per side, more than a practical E2E proof"),
            "{t}"
        );
    }

    #[test]
    fn a_proof_flat_within_each_scenario_is_inconclusive() {
        let row = |s: &str, c: Vec<f64>, k: Vec<f64>| ScenarioProof {
            scenario: s.into(),
            baseline_rate: None,
            baseline_cases: 0,
            control: SideCount {
                n: c.len() as u64,
                passed: 0,
                mean: None,
                values: c,
            },
            candidate: SideCount {
                n: k.len() as u64,
                passed: 0,
                mean: None,
                values: k,
            },
            p_value: None,
            ci_mean: None,
            ci_sd: None,
        };
        let flat = [
            row("memory_session_repeat", vec![0.0; 5], vec![0.0; 5]),
            row("context_compaction", vec![2.0; 5], vec![2.0; 5]),
        ];
        assert!(flat_rows(&flat));
        assert!(
            flat_rows_reason("prefix_changes", &flat)
                .contains("(memory_session_repeat 0.00, context_compaction 2.00)")
        );
        let moved = [row("a", vec![2.0; 5], vec![2.0, 2.0, 1.0, 2.0, 2.0])];
        assert!(!flat_rows(&moved));
        assert!(!flat_rows(&[row("a", vec![], vec![])]));
    }

    #[test]
    fn a_proof_is_not_spent_where_the_pattern_is_rare_everywhere() {
        let row = |s: &str, rate: Option<f64>| ScenarioProof {
            scenario: s.into(),
            baseline_rate: rate,
            baseline_cases: 21,
            control: SideCount {
                n: 0,
                passed: 0,
                mean: None,
                values: vec![],
            },
            candidate: SideCount {
                n: 0,
                passed: 0,
                mean: None,
                values: vec![],
            },
            p_value: None,
            ci_mean: None,
            ci_sd: None,
        };
        let why = rare_everywhere(&[row("canvas", Some(0.05))]).unwrap();
        assert!(why.contains("canvas 5% of 21"), "{why}");
        assert!(
            rare_everywhere(&[row("canvas", Some(0.05)), row("dispatch", Some(0.4))]).is_none()
        );
        assert!(
            rare_everywhere(&[row("x", None)]).is_none(),
            "no opportunity, no rate"
        );
        assert!(rare_everywhere(&[]).is_none());
    }

    #[test]
    fn power_is_known_before_the_proof_runs() {
        let row = |mean: f64, sd: f64| ScenarioProof {
            scenario: "s".into(),
            baseline_rate: Some(0.5),
            baseline_cases: 20,
            control: SideCount {
                n: 0,
                passed: 0,
                mean: None,
                values: vec![],
            },
            candidate: SideCount {
                n: 0,
                passed: 0,
                mean: None,
                values: vec![],
            },
            p_value: None,
            ci_mean: Some(mean),
            ci_sd: Some(sd),
        };
        // sd 200, 5 per side: 2.487 · 200 · √(2/5) ≈ 314.6; full removal of a
        // mean of 300 takes 2 · (2.487 · 200 / 300)² ≈ 5.5 → 6 per side
        let (mde, mean, full) = power(&[row(300.0, 200.0)], 5).unwrap();
        assert!(
            (mde - 314.6).abs() < 0.1 && mean == 300.0 && full == 6.0,
            "{mde} {full}"
        );
        let why = underpowered(&[row(300.0, 200.0)], 5, "chars").unwrap();
        assert!(why.contains("about 6 cases per side"), "{why}");
        // two scenarios at 5 each: 10 per side, enough to show it gone
        assert!(underpowered(&[row(300.0, 200.0), row(300.0, 200.0)], 5, "chars").is_none());
        let none = ScenarioProof {
            ci_mean: None,
            ci_sd: None,
            ..row(1.0, 1.0)
        };
        assert!(power(&[none], 5).is_none(), "no opportunity, no estimate");
        let few = ScenarioProof {
            baseline_cases: 2,
            ..row(300.0, 0.0)
        };
        assert!(power(&[few], 5).is_none(), "2 CI cases give no spread");
    }

    #[test]
    fn opposite_scenarios_are_named() {
        let row = |s: &str, c: f64, k: f64| ScenarioProof {
            scenario: s.into(),
            baseline_rate: None,
            baseline_cases: 0,
            control: SideCount {
                n: 5,
                passed: 5,
                mean: Some(c),
                values: vec![],
            },
            candidate: SideCount {
                n: 5,
                passed: 5,
                mean: Some(k),
                values: vec![],
            },
            p_value: None,
            ci_mean: None,
            ci_sd: None,
        };
        let t = scenario_split(&[row("a", 220.0, 0.0), row("b", 546.0, 725.6)]).unwrap();
        assert!(
            t.contains("down in a (220.0 to 0.0); up in b (546.0 to 725.6)"),
            "{t}"
        );
        assert_eq!(
            scenario_split(&[row("a", 220.0, 0.0), row("b", 546.0, 560.0)]),
            None
        );
    }

    fn case(passed: bool, awarded: f64, tokens: u64, errors: u64) -> Case {
        Case {
            key: "k".into(),
            gh_run_id: 1,
            artifact: "a".into(),
            scenario_id: "s".into(),
            repetition: None,
            model: "m".into(),
            provider: "p".into(),
            harness_build: None,
            passed,
            score: Score {
                awarded,
                possible: 100.0,
            },
            criteria: vec![],
            metrics: Metrics {
                tokens,
                call_errors: errors,
                steps: 5,
                ..Default::default()
            },
            started_at: None,
            completed_at: None,
        }
    }

    #[test]
    fn a_targeted_proof_reads_the_metric_on_its_scenario_and_guards_on_every_case() {
        let at = |sc: &str, passed: bool, tokens: u64| {
            let mut c = case(passed, 100.0, tokens, 0);
            c.scenario_id = sc.into();
            c
        };
        // spec_1 halves; the CI scenario beside it rises, and doesn't count
        let side = |spec: u64, ci: u64| -> Vec<Case> {
            (0..3)
                .map(|i| at("spec_1", true, spec + i))
                .chain((0..3).map(|i| at("minimal_path", true, ci + i)))
                .collect()
        };
        let (ctrl, cand) = (side(1000, 100), side(500, 900));
        fn refs(v: &[Case]) -> Vec<&Case> {
            v.iter().collect()
        }
        let out = compare_targeted(None, &refs(&ctrl), &refs(&cand), 3, true);
        assert_eq!(out.comparison.candidate.n, 3);
        assert_eq!(out.verdict, Verdict::Improved, "{}", out.reason);
        // a guardrail scenario failing in the candidate is a regression
        let mut worse = cand.clone();
        for c in worse.iter_mut().filter(|c| c.scenario_id == "minimal_path") {
            c.passed = false;
        }
        let out = compare_targeted(None, &refs(&ctrl), &refs(&worse), 3, true);
        assert_eq!(out.verdict, Verdict::Regression);
        assert!(out.reason.contains("pass rate"), "{}", out.reason);
    }

    #[test]
    fn criteria_that_fail_more_in_the_candidate_are_named() {
        let with = |ok: bool| {
            let mut c = case(true, if ok { 100.0 } else { 75.0 }, 10, 0);
            c.criteria = vec![Criterion {
                id: "discovery".into(),
                outcome: if ok { "passed" } else { "failed" }.into(),
                awarded: 0.0,
                possible: 25.0,
                summary: "discovery.a: {\"long\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}; discovery.registry_changed_notice: null".into(),
            }];
            c
        };
        let t = criteria_moves(&[with(true), with(true)], &[with(false), with(false)]).unwrap();
        assert!(
            t.contains("`discovery` in s failed in 2 of 2 candidate and 0 of 2 control cases"),
            "{t}"
        );
        assert!(t.contains("discovery.registry_changed_notice: null"), "{t}");
        assert_eq!(criteria_moves(&[with(false)], &[with(false)]), None);
    }

    #[test]
    fn mann_whitney_known_values() {
        // textbook: complete separation of 5 vs 5 -> 2 / C(10,5) = 2/252
        let p = mann_whitney(&[1.0, 2.0, 3.0, 4.0, 5.0], &[6.0, 7.0, 8.0, 9.0, 10.0]).unwrap();
        assert!((p - 2.0 / 252.0).abs() < 1e-12, "{p}");
        // symmetric overlap -> p = 1
        assert_eq!(mann_whitney(&[1.0, 4.0], &[2.0, 3.0]).unwrap(), 1.0);
        // all tied -> 1
        assert_eq!(mann_whitney(&[3.0; 4], &[3.0; 4]).unwrap(), 1.0);
        assert_eq!(mann_whitney(&[], &[1.0]), None);
        // exact 3 vs 3 with one overlap: U=1 -> p = 2 * (2/20)
        let p = mann_whitney(&[1.0, 2.0, 4.0], &[3.0, 5.0, 6.0]).unwrap();
        assert!((p - 0.2).abs() < 1e-12, "{p}");
    }

    #[test]
    fn van_elteren_tests_within_each_scenario() {
        let r = |lo: i32| (lo..lo + 5).map(f64::from).collect::<Vec<_>>();
        // one stratum is plain Mann-Whitney
        assert_eq!(van_elteren(&[(r(6), r(1))]), mann_whitney(&r(6), &r(1)));
        // two scenarios, each fully separated, on very different baselines:
        // per stratum W=40, E=27.5, var=22.92, weight 1/11 → z ≈ 3.693, p ≈ 0.00022
        let strata = [(r(100), r(90)), (r(10), r(0))];
        let p = van_elteren(&strata).unwrap();
        assert!((p - 0.000222).abs() < 2e-5, "{p}");
        let pooled = mann_whitney(&[r(100), r(10)].concat(), &[r(90), r(0)].concat()).unwrap();
        assert!(p < pooled, "stratified {p} vs pooled {pooled}");
        // no variation anywhere → 1
        assert_eq!(
            van_elteren(&[(vec![2.0; 5], vec![2.0; 5]), (vec![0.0; 5], vec![0.0; 5])]),
            Some(1.0)
        );
        assert_eq!(van_elteren(&[(vec![], vec![1.0])]), None);
    }

    #[test]
    fn normal_approximation_agrees_with_the_exact_test_near_the_cutoff() {
        let a: Vec<f64> = (0..13).map(f64::from).collect();
        let b: Vec<f64> = (5..18).map(f64::from).collect();
        let p = mann_whitney(&a, &b).unwrap(); // 26 observations -> normal path
        // computed independently with python's math.erfc: U=32, var=379.21, z=2.6703 (continuity corrected)
        assert!((p - 0.0075779).abs() < 1e-5, "{p}");
    }

    #[test]
    fn verdicts() {
        let ctrl: Vec<Case> = (0..5).map(|i| case(true, 90.0, 1000 + i * 10, 2)).collect();
        let better: Vec<Case> = (0..5).map(|i| case(true, 90.0, 500 + i * 10, 0)).collect();
        let (c, b): (Vec<&Case>, Vec<&Case>) = (ctrl.iter().collect(), better.iter().collect());
        let o = compare(None, &c, &b, 5, true);
        assert_eq!(o.verdict, Verdict::Improved, "{}", o.reason);
        // a side effect at p ≤ 0.10 is named even though it doesn't decide
        assert!(o.reason.contains("call_errors -100%"), "{}", o.reason);
        assert!(o.comparison.delta_pct.unwrap() < -40.0);
        assert!(o.comparison.p_value.unwrap() < 0.02);
        assert_eq!(
            o.secondary
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            [
                "input_tokens",
                "cached_input_tokens",
                "output_tokens",
                "call_errors",
                "steps"
            ]
        );
        // one value in every case of each side: a size, not a sample
        let fixed_ctrl: Vec<Case> = (0..5).map(|_| case(true, 90.0, 622, 0)).collect();
        let fixed_cand: Vec<Case> = (0..5).map(|_| case(true, 90.0, 454, 0)).collect();
        let o = compare(
            None,
            &fixed_ctrl.iter().collect::<Vec<_>>(),
            &fixed_cand.iter().collect::<Vec<_>>(),
            5,
            true,
        );
        assert_eq!(o.verdict, Verdict::Improved, "{}", o.reason);
        assert!(
            o.reason
                .contains("in every case of each side (-27%; no spread")
                && !o.reason.contains("p="),
            "{}",
            o.reason
        );
        assert!(deterministic(&o.comparison));
        let n = smoke_note(&o.guardrails, 5).unwrap();
        assert!(n.contains("about 60% of cases"), "{n}");
        assert!(o.reason.contains("held"), "{}", o.reason);
        // a score that slipped within its tolerance is named, not called held
        let mut slipped_cand = fixed_cand.clone();
        slipped_cand[0].score.awarded = 60.0;
        let o = compare(
            None,
            &fixed_ctrl.iter().collect::<Vec<_>>(),
            &slipped_cand.iter().collect::<Vec<_>>(),
            5,
            true,
        );
        assert_eq!(o.verdict, Verdict::Improved, "{}", o.reason);
        assert!(
            o.reason.contains("but mean score fell from") && !o.reason.contains("held"),
            "{}",
            o.reason
        );

        let o = compare(None, &b, &c, 5, true);
        assert_eq!(o.verdict, Verdict::Regression);

        let same = compare(None, &c, &c, 5, true);
        assert_eq!(same.verdict, Verdict::NoChange);
        // the same value in every case on both sides: the cases can't show it
        let flat: Vec<Case> = (0..5).map(|_| case(true, 90.0, 1000, 2)).collect();
        let f: Vec<&Case> = flat.iter().collect();
        let o = compare(None, &f, &f, 5, true);
        assert_eq!(o.verdict, Verdict::Inconclusive);
        assert!(
            o.reason.contains("don't exercise the change"),
            "{}",
            o.reason
        );

        // a guardrail beyond one case turns an improvement into a regression
        let worse_pass: Vec<Case> = (0..5).map(|i| case(i < 3, 90.0, 500, 0)).collect();
        let w: Vec<&Case> = worse_pass.iter().collect();
        let o = compare(None, &c, &w, 5, true);
        assert_eq!(o.verdict, Verdict::Regression);
        assert!(o.reason.contains("pass rate"));
        // one case lost is within the tolerance
        let one_lost: Vec<Case> = (0..5).map(|i| case(i < 4, 90.0, 500 + i * 10, 0)).collect();
        let l: Vec<&Case> = one_lost.iter().collect();
        assert_eq!(compare(None, &c, &l, 5, true).verdict, Verdict::Improved);

        // missing cases or an unfinished side are inconclusive
        assert_eq!(
            compare(None, &c, &b[..3], 5, true).verdict,
            Verdict::Inconclusive
        );
        assert_eq!(
            compare(None, &c, &b, 5, false).verdict,
            Verdict::Inconclusive
        );
    }

    #[test]
    fn opportunity_metric_drives_the_comparison() {
        let mk = |errors: u64| {
            let mut c = case(true, 90.0, 1000, 0);
            c.metrics
                .errors_by_signature
                .insert("a::f · e".into(), errors);
            c
        };
        let ctrl: Vec<Case> = (0..5).map(|_| mk(3)).collect();
        let cand: Vec<Case> = (0..5).map(|_| mk(0)).collect();
        let (c, k): (Vec<&Case>, Vec<&Case>) = (ctrl.iter().collect(), cand.iter().collect());
        let o = compare(
            Some((
                Kind::CallError,
                "a · e",
                "errors_by_signature[a · e]",
                "errors/case",
            )),
            &c,
            &k,
            5,
            true,
        );
        assert_eq!(o.verdict, Verdict::Improved);
        assert_eq!(o.comparison.control.mean, Some(3.0));
        assert_eq!(o.comparison.delta_pct, Some(-100.0));
        assert_eq!(
            o.secondary.len(),
            6,
            "tokens, its uncached/cached input and output split, call_errors and steps stay as secondary"
        );
    }

    #[test]
    fn the_stack_follows_what_ci_runs_the_scenario_on() {
        let have: BTreeSet<String> = ["default", "memory", "workflow", "memory-off"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let pick = |suites: &[&str]| stack_for(suites, &have, "default");
        assert_eq!(
            pick(&["pr", "pr", "memory"]),
            "default",
            "most common suite `pr` has no stack file"
        );
        assert_eq!(pick(&["memory", "pr", "memory"]), "memory");
        assert_eq!(
            pick(&["memory-learning", "memory-learning", "pr"]),
            "memory",
            "the part before the first '-'"
        );
        assert_eq!(
            pick(&["memory-off", "memory-off"]),
            "memory-off",
            "an exact stack file wins over the prefix"
        );
        assert_eq!(pick(&["after-release"]), "default");
        assert_eq!(pick(&[]), "default");
        // one dispatch, one stack: only scenarios sharing the top-ranked one's stack stay
        let ranked: Vec<(String, String)> = [
            ("a", "memory"),
            ("b", "default"),
            ("c", "memory"),
            ("d", "memory"),
        ]
        .iter()
        .map(|(s, k)| (s.to_string(), k.to_string()))
        .collect();
        assert_eq!(
            keep_one_stack(&ranked, 2),
            ("memory".to_string(), vec!["a".to_string(), "c".to_string()])
        );
        assert_eq!(keep_one_stack(&[], 3).1, Vec::<String>::new());
    }

    #[test]
    fn the_rule_states_the_real_thresholds() {
        let r = rule("prefix_changes");
        assert!(r.starts_with("Improved when prefix_changes per case drops by at least 5% with p ≤ 0.10 (Mann-Whitney, two-sided; with several scenarios, van Elteren: ranked within each scenario) and pass rate and mean score stay within one case of the control"), "{r}");
    }

    #[test]
    fn suite_json_has_the_dispatch_shape() {
        let s = suite_json("fx_1", &["a".into(), "b".into()], 5, "L", "P");
        assert_eq!(
            s,
            json!({"id":"eval-fx-1","label":"L","purpose":"P","scenarios":["a","b"],"repetitions":5,"technical_retries":0,
                   "lane":"local-pr","metrics":["completion_rate"],"modules":[]})
        );
        assert_eq!(request("fx_1", 1, Side::Control), "eval-fx_1-control");
        assert_eq!(
            request("fx_1", 3, Side::Candidate),
            "eval-fx_1-a3-candidate"
        );
    }

    #[test]
    fn stack_pinning_rewrites_harness_and_adds_missing_workers() {
        let yaml = include_str!("../tests/fixtures/stack-default.yaml");
        let out = pin_stack(
            yaml,
            "iii-hq/workers",
            "abc123",
            &["harness".into(), "coder".into()],
        )
        .unwrap();
        let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(&out).unwrap();
        let h = &doc["containers"]["harness"];
        assert_eq!(h["worker"].as_str(), Some("package://harness"));
        assert_eq!(h["commit"].as_str(), Some("abc123"));
        assert_eq!(h["repository"].as_str(), Some("iii-hq/workers"));
        assert_eq!(h["path"].as_str(), Some("harness"));
        assert!(
            h.get("version").is_none(),
            "a pinned container carries no version"
        );
        assert_eq!(
            doc["containers"]["coder"]["commit"].as_str(),
            Some("abc123"),
            "absent worker added"
        );
        assert_eq!(
            doc["containers"]["coder"]["worker"].as_str(),
            Some("package://coder")
        );
        // untouched containers and the rest of the stack stay as they were
        assert_eq!(doc["containers"]["fp"]["version"].as_str(), Some("latest"));
        assert_eq!(doc["startup_timeout"].as_str(), Some("5m"));
        assert_eq!(doc["iii"].as_str(), Some("latest"));
        assert!(pin_stack("iii: latest\n", "r", "c", &["harness".into()]).is_err());
    }
}
