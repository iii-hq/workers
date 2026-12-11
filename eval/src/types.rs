//! The 0.4 wire contract, mirrored from `ui/src/types.ts`. Change both together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

// ---------- configuration ----------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub repo_path: String,
    pub workers_repo: String,
    pub e2e_repo: String,
    pub e2e_workflow: String,
    pub ingest: IngestCfg,
    pub proof: ProofCfg,
    pub fix: FixCfg,
    pub pull_request: PrCfg,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct IngestCfg {
    pub enabled: bool,
    pub every_minutes: u64,
    pub days: u64,
    pub max_runs: u64,
    pub suites: Vec<String>,
    /// Stop a round when GitHub's remaining core quota drops below this.
    pub api_reserve: u64,
    /// At most this many artifact downloads per round.
    pub max_downloads: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ProofCfg {
    pub repetitions: u64,
    pub model: String,
    pub stack: String,
    /// At most this many scenarios per proof: the most affected, then the cheapest.
    pub max_scenarios: u64,
    /// The harness-e2e commit that runs targeted scenarios (`specs`), pinned in
    /// the stack; empty runs the released runner.
    pub spec_runner_commit: String,
    /// The harness-e2e ref a dispatch with a targeted scenario runs its
    /// workflow scripts from; empty is the default branch.
    pub spec_workflow_ref: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct FixCfg {
    pub claude_bin: String,
    pub model: Option<String>,
    pub max_minutes: u64,
    pub max_concurrent: u64,
    /// Free disk (GB) a session needs before it starts; Harness builds take ~40 GB.
    #[serde(default = "default_min_free_gb")]
    pub min_free_gb: u64,
}

fn default_min_free_gb() -> u64 {
    40
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PrCfg {
    pub enabled: bool,
    pub draft: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            repo_path: "/home/ubuntu/workers".into(),
            workers_repo: "iii-hq/workers".into(),
            e2e_repo: "iii-hq/harness-e2e".into(),
            e2e_workflow: "exact-stack-e2e.yml".into(),
            ingest: IngestCfg::default(),
            proof: ProofCfg::default(),
            fix: FixCfg::default(),
            pull_request: PrCfg::default(),
        }
    }
}
impl Default for IngestCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            every_minutes: 30,
            days: 7,
            max_runs: 60,
            suites: vec![],
            api_reserve: 2000,
            max_downloads: 400,
        }
    }
}
impl Default for ProofCfg {
    fn default() -> Self {
        Self {
            repetitions: 5,
            model: "deepseek/deepseek-flash".into(),
            stack: "default".into(),
            max_scenarios: 2,
            spec_runner_commit: String::new(),
            spec_workflow_ref: String::new(),
        }
    }
}
impl Default for FixCfg {
    fn default() -> Self {
        Self {
            claude_bin: "claude".into(),
            model: None,
            max_minutes: 60,
            max_concurrent: 1,
            min_free_gb: default_min_free_gb(),
        }
    }
}
impl Default for PrCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            draft: true,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("ingest.every_minutes", self.ingest.every_minutes),
            ("ingest.days", self.ingest.days),
            ("ingest.max_runs", self.ingest.max_runs),
            ("ingest.max_downloads", self.ingest.max_downloads),
            ("proof.repetitions", self.proof.repetitions),
            ("proof.max_scenarios", self.proof.max_scenarios),
            ("fix.max_minutes", self.fix.max_minutes),
            ("fix.max_concurrent", self.fix.max_concurrent),
        ];
        if let Some((name, _)) = positive.iter().find(|(_, v)| *v == 0) {
            return Err(format!("{name} must be at least 1"));
        }
        let texts = [
            ("repo_path", &self.repo_path),
            ("workers_repo", &self.workers_repo),
            ("e2e_repo", &self.e2e_repo),
            ("e2e_workflow", &self.e2e_workflow),
            ("proof.model", &self.proof.model),
            ("proof.stack", &self.proof.stack),
            ("fix.claude_bin", &self.fix.claude_bin),
        ];
        if let Some((name, _)) = texts.iter().find(|(_, v)| v.trim().is_empty()) {
            return Err(format!("{name} must not be empty"));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct IngestState {
    /// idle | reading | paused | failed
    pub state: String,
    pub message: String,
    pub running: bool,
    pub last_started_at: Option<String>,
    pub last_finished_at: Option<String>,
    pub last_success_at: Option<String>,
    pub next_at: Option<String>,
    pub paused_until: Option<String>,
    pub last_error: Option<String>,
    pub last_new_runs: u64,
    pub quota: Option<QuotaInfo>,
    pub runs: u64,
    pub cases: u64,
    /// Epoch seconds the last read started and the quota reset; for scheduling only.
    #[serde(skip)]
    pub started_secs: i64,
    #[serde(skip)]
    pub paused_secs: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct QuotaInfo {
    pub remaining: u64,
    pub limit: u64,
    pub reserve: u64,
    pub reset_at: String,
}

fn default_origin() -> String {
    "api".into()
}

// ---------- runs and cases ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RunSource {
    Ci,
    Proof,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Control,
    Candidate,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProofTag {
    pub fix_id: String,
    pub side: Side,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    pub gh_run_id: u64,
    pub url: String,
    pub title: String,
    pub suite: String,
    pub model: String,
    pub request: Option<String>,
    pub created_at: String,
    pub conclusion: String,
    pub source: RunSource,
    pub proof: Option<ProofTag>,
    pub harness_build: Option<String>,
    pub case_keys: Vec<String>,
    pub cases_passed: u64,
    pub cases_total: u64,
    pub tokens_per_case: Option<f64>,
    pub errors_per_case: Option<f64>,
    pub ingest_error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FunctionStats {
    pub calls: u64,
    pub errors: u64,
    pub repeats: u64,
    pub result_chars: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub steps: u64,
    pub calls: u64,
    pub call_errors: u64,
    pub repeated_calls: u64,
    pub rediscoveries: u64,
    pub input_uncached: u64,
    pub cache_read: u64,
    pub output: u64,
    pub reasoning: u64,
    pub tokens: u64,
    pub cost_usd: Option<f64>,
    pub first_step_uncached: u64,
    pub prefix_changes: u64,
    pub notices: u64,
    pub notice_chars: u64,
    pub notice_chars_by_kind: BTreeMap<String, u64>,
    pub result_chars: u64,
    pub by_function: BTreeMap<String, FunctionStats>,
    pub errors_by_signature: BTreeMap<String, u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Criterion {
    pub id: String,
    pub outcome: String,
    pub awarded: f64,
    pub possible: f64,
    pub summary: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Score {
    pub awarded: f64,
    pub possible: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Case {
    pub key: String,
    pub gh_run_id: u64,
    pub artifact: String,
    pub scenario_id: String,
    pub repetition: Option<u64>,
    pub model: String,
    pub provider: String,
    pub harness_build: Option<String>,
    pub passed: bool,
    pub score: Score,
    pub criteria: Vec<Criterion>,
    pub metrics: Metrics,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

// ---------- opportunities ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    CallError,
    RepeatedCall,
    Rediscovery,
    NoticeWeight,
    PrefixChange,
    FirstStepMiss,
    CriterionFailure,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Efficiency,
    Reliability,
    Quality,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum OppStatus {
    Open,
    Fixing,
    Fixed,
    Dismissed,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Evidence {
    pub case_key: String,
    pub gh_run_id: u64,
    pub run_url: String,
    pub scenario_id: String,
    pub entry_id: Option<String>,
    pub excerpt: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct OppMetric {
    pub name: String,
    pub unit: String,
    pub per_case: f64,
    pub cases_affected: u64,
    pub cases_total: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct OppTotal {
    pub value: f64,
    pub unit: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Impact {
    pub value: f64,
    pub unit: String,
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Opportunity {
    pub id: String,
    pub kind: Kind,
    pub group: Group,
    pub key: String,
    pub title: String,
    pub detail: String,
    pub metric: OppMetric,
    pub impact: Impact,
    /// The estimate over the whole window: impact.value x cases_total.
    #[serde(default)]
    pub total: OppTotal,
    /// Why this may not be a Harness problem worth fixing, or null.
    #[serde(default)]
    pub caveat: Option<String>,
    pub scenarios: Vec<String>,
    pub evidence: Vec<Evidence>,
    pub first_seen: String,
    pub last_seen: String,
    pub status: OppStatus,
    pub dismissed_reason: Option<String>,
    pub fix_ids: Vec<String>,
    /// Per scenario, how often the pattern shows in CI (`opportunities::get` only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenario_rates: Vec<ScenarioRate>,
    /// The targeted scenario written for it (`opportunities::get` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targeted: Option<TargetedScenario>,
}

#[derive(Serialize)]
pub struct Window {
    pub from: String,
    pub to: String,
    pub runs: u64,
    pub cases: u64,
}

// ---------- fixes ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FixStatus {
    Queued,
    Preparing,
    Coding,
    Pushed,
    Proving,
    Comparing,
    Done,
    Failed,
    Cancelled,
}

impl FixStatus {
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Improved,
    NoChange,
    Regression,
    Inconclusive,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProofSide {
    pub request: String,
    pub commit: String,
    pub gh_run_id: Option<u64>,
    pub url: Option<String>,
    pub status: String, // dispatching | queued | in_progress | completed | not_found
    pub conclusion: Option<String>,
    pub cases: u64,
    /// Why the run failed before any case ran: the first error line of its log.
    #[serde(default)]
    pub failure: Option<String>,
    /// The exact stack YAML dispatched, so the run can be repeated.
    #[serde(default)]
    pub stack: Option<String>,
    /// The harness-e2e commit the run's workflow ran at.
    #[serde(default)]
    pub e2e_sha: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SideStat {
    pub mean: Option<f64>,
    pub n: u64,
    /// Sample standard deviation; null when n < 2.
    #[serde(default)]
    pub sd: Option<f64>,
    /// The per-case values, in case order.
    #[serde(default)]
    pub values: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MetricComparison {
    pub name: String,
    pub unit: String,
    pub control: SideStat,
    pub candidate: SideStat,
    pub delta_pct: Option<f64>,
    pub p_value: Option<f64>,
    #[serde(default = "default_test")]
    pub test: String,
}

fn default_test() -> String {
    "Mann-Whitney U, two-sided".into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SideCount {
    pub n: u64,
    pub passed: u64,
    pub mean: Option<f64>,
    /// The metric per case of this scenario, in run order.
    #[serde(default)]
    pub values: Vec<f64>,
}

/// Per proof scenario: did it exercise the pattern, and how each side did.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ScenarioProof {
    pub scenario: String,
    pub baseline_rate: Option<f64>,
    pub baseline_cases: u64,
    pub control: SideCount,
    pub candidate: SideCount,
    /// Mann-Whitney between the two sides of this scenario alone.
    #[serde(default)]
    pub p_value: Option<f64>,
    /// The metric per case in this scenario's CI cases of the window: the
    /// spread a proof has to see through, known before it runs.
    #[serde(default)]
    pub ci_mean: Option<f64>,
    #[serde(default)]
    pub ci_sd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Guardrail {
    pub name: String,
    pub control: Option<f64>,
    pub candidate: Option<f64>,
    pub ok: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Proof {
    /// The stack both sides ran on (`stacks/<stack>.yaml` of the E2E repo).
    #[serde(default)]
    pub stack: String,
    /// The decision rule in one sentence, from the real thresholds.
    #[serde(default)]
    pub rule: String,
    pub suite_id: String,
    pub scenarios: Vec<String>,
    pub repetitions: u64,
    pub model: String,
    pub control: ProofSide,
    pub candidate: ProofSide,
    pub comparison: Option<MetricComparison>,
    pub secondary: Vec<MetricComparison>,
    pub guardrails: Vec<Guardrail>,
    /// Filled once the runs are read (baseline columns from the start).
    #[serde(default)]
    pub by_scenario: Vec<ScenarioProof>,
    pub cost_usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ClaudeInfo {
    pub session_id: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub num_turns: Option<u64>,
    pub cost_usd: Option<f64>,
    pub summary: Option<String>,
    pub log: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CommitInfo {
    pub sha: String,
    pub title: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PullRequest {
    pub url: String,
    pub number: u64,
    pub draft: bool,
    /// "open", "closed" or "merged", as GitHub last said; None until the first check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FixError {
    pub stage: FixStatus,
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Fix {
    pub id: String,
    /// Who started it: "console", "api" or what the caller passed.
    #[serde(default = "default_origin")]
    pub origin: String,
    pub opportunity_id: Option<String>,
    pub objective: String,
    pub notes: Option<String>,
    pub status: FixStatus,
    pub stage_detail: String,
    pub created_at: String,
    pub updated_at: String,
    pub base_sha: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub claude: ClaudeInfo,
    pub commits: Vec<CommitInfo>,
    pub diff_stat: Option<String>,
    pub changed_paths: Vec<String>,
    pub proof: Option<Proof>,
    pub verdict: Option<Verdict>,
    pub verdict_reason: Option<String>,
    pub pull_request: Option<PullRequest>,
    /// What the PR would contain right now; set only by eval::fixes::get.
    #[serde(default)]
    pub pr_preview: Option<PrPreview>,
    pub error: Option<FixError>,
    /// Earlier attempts, oldest first; set only by eval::fixes::get.
    #[serde(default)]
    pub attempts: Vec<Attempt>,
    /// How much of the diff is code; set only by eval::fixes::get.
    #[serde(default)]
    pub diff_note: Option<String>,
    /// The current attempt's number, as its proof requests carry it; set only by eval::fixes::get.
    #[serde(default)]
    pub attempt: u64,
    /// What Claude Code was told in the current attempt; set only by eval::fixes::get.
    #[serde(default)]
    pub briefing: Option<String>,
    /// Scenarios the next proof should run, when someone named them: Claude Code
    /// (a `Proof scenarios:` line) or the user (retry from proving).
    #[serde(default)]
    pub requested_scenarios: Vec<String>,
    /// "Claude Code" or "you".
    #[serde(default)]
    pub requested_by: Option<String>,
    /// How often the pattern shows in CI per scenario of the opportunity,
    /// so scenarios can be named before a proof is spent (view only).
    #[serde(default)]
    pub scenario_rates: Vec<ScenarioRate>,
    /// The targeted scenario this fix froze at its start (view only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targeted: Option<TargetedScenario>,
}

/// The share of a scenario's CI cases in the window that show the pattern.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ScenarioRate {
    pub scenario: String,
    pub rate: Option<f64>,
    pub cases: u64,
    /// The smallest drop a proof of this scenario alone, at the configured
    /// repetitions, would reliably show, as a share of its CI mean.
    #[serde(default)]
    pub detectable_drop: Option<f64>,
    /// The metric per case in the scenario's CI cases (from at least 5), and
    /// the configured repetitions: what the page combines for a set of scenarios.
    #[serde(default)]
    pub ci_mean: Option<f64>,
    #[serde(default)]
    pub ci_sd: Option<f64>,
    #[serde(default)]
    pub repetitions: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PrPreview {
    pub title: String,
    pub body: String,
}

/// One finished attempt of a fix, as the next Claude Code session is told about it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Attempt {
    pub summary: Option<String>,
    pub commits: Vec<CommitInfo>,
    pub verdict: Option<Verdict>,
    pub verdict_reason: Option<String>,
    pub comparison: Option<MetricComparison>,
    #[serde(default)]
    pub by_scenario: Vec<ScenarioProof>,
    /// The whole proof of that attempt (runs, rule, guardrails), when it had one.
    #[serde(default)]
    pub proof: Option<Proof>,
    /// How it ended when it failed.
    #[serde(default)]
    pub error: Option<FixError>,
    #[serde(default)]
    pub ended_at: Option<String>,
    /// The attempt number its proof requests carry (`-a<N>-`); None in older records.
    #[serde(default)]
    pub number: Option<u64>,
    /// The user's note that attempt ran with.
    #[serde(default)]
    pub notes: Option<String>,
    /// What Claude Code was told; set only by eval::fixes::get.
    #[serde(default)]
    pub briefing: Option<String>,
}

/// What the page never sees: the opportunity snapshot the fix was started
/// from and the proof attempt counter (a retry dispatches new requests).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FixRec {
    pub fix: Fix,
    /// The targeted scenario frozen when the fix started: the briefing shows
    /// it and the proof runs it, whatever happens to the opportunity's since.
    #[serde(default)]
    pub spec: Option<TargetedScenario>,
    /// Earlier attempts (oldest first), kept when a retry from coding starts over.
    #[serde(default)]
    pub attempts: Vec<Attempt>,
    pub opp: Option<Opportunity>,
    #[serde(default)]
    pub attempt: u64,
    /// The running Claude Code session: it is detached from the worker and
    /// writes to `claude_log`, so a worker restart picks it up again.
    #[serde(default)]
    pub claude_pid: Option<u32>,
    #[serde(default)]
    pub claude_log: Option<String>,
}

/// The control alone on a targeted scenario: does it provoke the pattern, and
/// how much does the metric spread, so the proof's repetitions are known.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Probe {
    pub request: String,
    pub repetitions: u64,
    #[serde(default)]
    pub stack: Option<String>,
    #[serde(default)]
    pub gh_run_id: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
    /// dispatching | queued | in_progress | completed | not_found
    pub status: String,
    #[serde(default)]
    pub e2e_sha: Option<String>,
    /// The opportunity's metric per case of the targeted scenario.
    #[serde(default)]
    pub values: Vec<f64>,
    #[serde(default)]
    pub passed: u64,
    /// Share of cases where the pattern shows (metric above zero).
    #[serde(default)]
    pub rate: Option<f64>,
    #[serde(default)]
    pub mean: Option<f64>,
    #[serde(default)]
    pub sd: Option<f64>,
    /// Repetitions a proof needs to reliably show the pattern halved.
    #[serde(default)]
    pub repetitions_needed: Option<u64>,
}

/// A harness-e2e scenario written for one opportunity by a Claude Code
/// session that does not fix it, probed on the control, frozen by hash.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TargetedScenario {
    pub opportunity_id: String,
    /// writing | probing | ready | unusable | failed
    pub status: String,
    pub detail: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// The spec as sent in the suite's `specs` (harness-e2e contract v1).
    #[serde(default)]
    pub spec: Option<serde_json::Value>,
    /// `sha256:<hex>` of the canonical spec, as the runner reports it.
    #[serde(default)]
    pub sha256: Option<String>,
    /// What the author session said about the scenario.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub probe: Option<Probe>,
    pub created_at: String,
    pub updated_at: String,
}
