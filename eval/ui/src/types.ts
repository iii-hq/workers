// The eval 0.4 wire contract (see ../../SPECIFICATION.md §7).
// The Rust backend serializes exactly these shapes (serde snake_case field
// names, `null` for unknown values, timestamps as RFC 3339 UTC strings).
// Change this file and the Rust structs together.

export type Iso = string

// ---------- configuration ----------

export interface Config {
  repo_path: string
  workers_repo: string
  e2e_repo: string
  e2e_workflow: string
  ingest: {
    enabled: boolean
    every_minutes: number
    days: number
    max_runs: number
    suites: string[]
    api_reserve: number // stop a read while fewer GitHub API calls than this are left (the quota is the whole account's)
    max_downloads: number // artifact downloads per read
  }
  proof: {
    repetitions: number
    model: string
    stack: string
    max_scenarios: number
    spec_runner_commit: string // the harness-e2e commit that runs targeted scenarios; empty runs the stack's own
    spec_workflow_ref: string // the harness-e2e ref a targeted dispatch takes its workflow from; empty is the default branch
  }
  fix: { claude_bin: string; model: string | null; max_minutes: number; max_concurrent: number; min_free_gb: number }
  pull_request: { enabled: boolean; draft: boolean }
}

export interface Health {
  ok: boolean
  detail: string // e.g. "logged in as ytallo", "claude 2.1.340", "/home/ubuntu/workers on main@6c296bc"
}

export interface IngestState {
  // One state for the page to show: reading now, paused by the GitHub API
  // quota reserve, idle and healthy, or the last read failed.
  state: 'idle' | 'reading' | 'paused' | 'failed'
  message: string // one plain sentence for that state, e.g. "Up to date. Next read at 04:40 UTC." / "Paused until 04:13 UTC: 1,703 GitHub API calls left this hour, below the 2,000 kept for other tools."
  running: boolean
  last_started_at: Iso | null
  last_finished_at: Iso | null
  last_success_at: Iso | null // last read that finished without error or pause
  next_at: Iso | null // next scheduled read (null when automatic reading is off)
  paused_until: Iso | null // set while state == 'paused'
  last_error: string | null // a real failure of the last read (never the quota pause); cleared by a read that finishes
  last_new_runs: number // campaigns added by the last read
  quota: { remaining: number; limit: number; reserve: number; reset_at: Iso } | null // last seen GitHub core quota
  runs: number // campaigns stored (baseline + proof)
  cases: number // case records stored
}

export interface IngestResponse {
  started: boolean
  reason: string | null // why not, e.g. the pause sentence or "A read is already running."
}

export interface ConfigResponse {
  config: Config
  data_dir: string
  health: { gh: Health; claude: Health; repo: Health }
  ingest: IngestState
}

// ---------- runs and cases ----------

export type RunSource = 'ci' | 'proof'

export interface Run {
  gh_run_id: number
  url: string // https://github.com/<e2e_repo>/actions/runs/<id>
  title: string
  suite: string
  model: string // "deepseek/deepseek-flash"
  request: string | null
  created_at: Iso
  conclusion: 'success' | 'failure'
  source: RunSource
  proof: { fix_id: string; side: 'control' | 'candidate' } | null
  harness_build: string | null // commit the harness reported (origin.build), first case's
  case_keys: string[]
  cases_passed: number
  cases_total: number
  tokens_per_case: number | null // mean of Case.metrics.tokens
  errors_per_case: number | null // mean of Case.metrics.call_errors
  ingest_error: string | null
}

export interface FunctionStats {
  calls: number
  errors: number
  repeats: number
  result_chars: number
}

export interface Metrics {
  steps: number
  calls: number
  call_errors: number
  repeated_calls: number
  rediscoveries: number
  input_uncached: number
  cache_read: number
  output: number
  reasoning: number
  tokens: number // Σ input + Σ output (E2E definition)
  cost_usd: number | null // null when any step had no cost
  first_step_uncached: number
  prefix_changes: number
  notices: number
  notice_chars: number
  notice_chars_by_kind: Record<string, number>
  result_chars: number
  by_function: Record<string, FunctionStats>
  errors_by_signature: Record<string, number> // "<function> · <signature>" -> count
}

export interface Criterion {
  id: string
  outcome: string // "passed" | "failed" | ...
  awarded: number
  possible: number
  summary: string
}

export interface Case {
  key: string // "<gh_run_id>/<artifact name>"
  gh_run_id: number
  artifact: string
  scenario_id: string
  repetition: number | null
  model: string
  provider: string
  harness_build: string | null
  passed: boolean
  score: { awarded: number; possible: number }
  criteria: Criterion[]
  metrics: Metrics
  started_at: Iso | null
  completed_at: Iso | null
}

export interface RunsListResponse {
  runs: Run[]
  total: number
}

export interface CaseResponse {
  case: Case
  run: Run
}

// ---------- opportunities ----------

export type OpportunityKind =
  | 'call_error'
  | 'repeated_call'
  | 'rediscovery'
  | 'notice_weight'
  | 'prefix_change'
  | 'first_step_miss'
  | 'criterion_failure'

export type OpportunityGroup = 'efficiency' | 'reliability' | 'quality'
export type OpportunityStatus = 'open' | 'fixing' | 'fixed' | 'dismissed'

export interface Evidence {
  case_key: string
  gh_run_id: number
  run_url: string
  scenario_id: string
  entry_id: string | null
  excerpt: string // ≤ 400 chars, may be truncated with "…"
}

export interface Opportunity {
  id: string
  kind: OpportunityKind
  group: OpportunityGroup
  key: string // e.g. "coder::edit · invalid_args", "hook:mention_providers"
  title: string // one sentence
  detail: string // 1–3 sentences: what was seen and why it may matter
  metric: {
    name: string // the Metrics field or derived measure a fix must lower, e.g. "errors_by_signature[coder::edit · invalid_args]"
    unit: string // "errors/case", "chars/case", "tokens/case", "failure rate"
    per_case: number // mean over the cases of the window (all cases, not only affected)
    cases_affected: number
    cases_total: number
  }
  impact: { value: number; unit: string; note: string } // estimate per case of its scenarios, e.g. {value: 1200, unit: "tokens/case", note: "how it is estimated, one plain sentence"}
  total: { value: number; unit: string } // the estimate over the whole window = impact.value × cases_total, e.g. {value: 4.2e6, unit: "tokens"}; the default ranking key
  caveat: string | null // why this may not be a Harness problem worth fixing (scenario baseline, by design, fixture, cold start); null when nothing suggests that
  scenarios: string[]
  evidence: Evidence[] // ≤ 10
  first_seen: Iso
  last_seen: Iso
  status: OpportunityStatus
  dismissed_reason: string | null
  fix_ids: string[]
  scenario_rates?: ScenarioRate[] // eval::opportunities::get only
  targeted?: TargetedScenario | null // eval::opportunities::get only
}

/** The control alone on a targeted scenario: does it provoke the pattern, and how much does the metric spread. */
export interface Probe {
  request: string
  repetitions: number
  gh_run_id?: number | null
  url?: string | null
  status: string // dispatching | queued | in_progress | completed | not_found
  values: number[] // the opportunity's metric per case
  passed: number
  rate?: number | null // share of cases where the pattern shows
  mean?: number | null
  sd?: number | null
  repetitions_needed?: number | null // per side, to show the pattern halved
}

/** A harness-e2e scenario written for one opportunity by a session that does not fix it, probed on the control, frozen by hash in a fix. */
export interface TargetedScenario {
  opportunity_id: string
  status: 'writing' | 'probing' | 'ready' | 'unusable' | 'failed'
  detail: string
  notes?: string | null
  spec?: { id: string; title?: string; purpose?: string; prompt: string; followups?: string[]; agent?: string; checks?: { id: string; description: string }[] } | null
  sha256?: string | null
  summary?: string | null
  cost_usd?: number | null
  probe?: Probe | null
  created_at: Iso
  updated_at: Iso
}

export interface OpportunitiesResponse {
  window: { from: Iso; to: Iso; runs: number; cases: number }
  opportunities: Opportunity[] // sorted: no caveat first; then total.value desc (token totals before point totals)
}

// ---------- fixes ----------

export type FixStatus =
  | 'queued'
  | 'preparing'
  | 'coding'
  | 'pushed'
  | 'proving'
  | 'comparing'
  | 'done'
  | 'failed'
  | 'cancelled'

export type Verdict = 'improved' | 'no_change' | 'regression' | 'inconclusive'

export interface ProofSide {
  request: string // "eval-<fix>-control"
  commit: string
  gh_run_id: number | null
  url: string | null
  status: 'dispatching' | 'queued' | 'in_progress' | 'completed' | 'not_found' | 'not dispatched'
  conclusion: string | null
  cases: number // ingested cases
  failure: string | null // why the run failed before any case ran (first error line of its GitHub log)
  stack?: string | null // the exact stack YAML dispatched
  e2e_sha?: string | null // the harness-e2e commit the run's workflow ran at
}

export interface SideStats {
  mean: number | null
  n: number
  sd: number | null // sample standard deviation; null when n < 2
  values: number[] // the per-case values, in case order (for audit)
}

export interface MetricComparison {
  name: string
  unit: string
  control: SideStats
  candidate: SideStats
  delta_pct: number | null // (candidate - control) / control * 100
  p_value: number | null
  test: string // "Mann-Whitney U, two-sided"
}

// Per proof scenario: did it exercise the pattern, and how each side did.
export interface ScenarioProof {
  scenario: string
  baseline_rate: number | null // share of this scenario's CI cases in the window where the opportunity's pattern occurred (null without an opportunity)
  baseline_cases: number // CI cases of this scenario in the window
  control: { n: number; passed: number; mean: number | null; values?: number[] } // mean of the main metric; values per case, in run order
  candidate: { n: number; passed: number; mean: number | null; values?: number[] }
  p_value?: number | null // Mann-Whitney between the two sides of this scenario alone
}

// How often an opportunity's pattern shows in CI per scenario, to name proof scenarios before spending.
export interface ScenarioRate {
  scenario: string
  rate: number | null // share of the scenario's CI cases in the window that show the pattern
  cases: number
  detectable_drop?: number | null // smallest drop a proof of this scenario alone (configured repetitions) would reliably show, as a share of its CI mean
  ci_mean?: number | null // the metric per case in the scenario's CI cases (from at least 5)
  ci_sd?: number | null
  repetitions?: number // proof.repetitions now
}

export interface Guardrail {
  name: string // "pass rate", "mean score"
  control: number | null
  candidate: number | null
  ok: boolean
}

export interface Fix {
  id: string // "fx_<8 hex>"
  opportunity_id: string | null
  objective: string // the opportunity title or the free objective
  notes: string | null
  origin: string // who started it: "console" (the page), "api" (a direct eval::fixes::start call) or what the caller passed
  status: FixStatus
  stage_detail: string // one human sentence about what happens now / what ended it
  created_at: Iso
  updated_at: Iso
  base_sha: string | null
  branch: string | null // "eval/<fix id>"
  worktree: string | null
  claude: {
    session_id: string | null
    started_at: Iso | null
    ended_at: Iso | null
    num_turns: number | null
    cost_usd: number | null // notional, reported by Claude Code; the subscription is not billed per token
    summary: string | null // Claude Code's final message
    log: string[] // last ≤ 40 condensed events, oldest first: "Read harness/src/skills.rs", "Bash: cargo test -p harness skills", "…"
  }
  commits: { sha: string; title: string }[]
  diff_stat: string | null // `git diff --stat base..head` last line, e.g. "3 files changed, 40 insertions(+), 12 deletions(-)"
  changed_paths: string[]
  proof: {
    suite_id: string
    scenarios: string[]
    repetitions: number
    model: string
    control: ProofSide
    candidate: ProofSide
    comparison: MetricComparison | null
    secondary: MetricComparison[] // tokens, call_errors, steps
    guardrails: Guardrail[]
    by_scenario: ScenarioProof[] // filled once the runs are read; [] before
    stack: string // the E2E stack both sides ran on (stacks/<stack>.yaml): the one CI uses for these scenarios, else the configured default
    rule: string // the decision rule in one sentence, e.g. "Improved when prefix_changes per case drops by at least 5% with p ≤ 0.10 (Mann-Whitney, two-sided) and pass rate and mean score stay within one case of the control."
    cost_usd: number | null // Σ known subject cost of both sides; known once the runs are read
  } | null
  verdict: Verdict | null
  verdict_reason: string | null // one sentence
  pull_request: { url: string; number: number; draft: boolean; state?: 'open' | 'closed' | 'merged' } | null // state: what GitHub last said, checked every 10 minutes; absent until the first check
  pr_preview: { title: string; body: string } | null // what the PR would contain right now (eval::fixes::get only; null in the list and when there are no commits)
  error: { stage: FixStatus; message: string } | null
  attempts: Attempt[] // earlier attempts, oldest first (eval::fixes::get only; [] in the list)
  attempt: number // the current attempt's number, as its proof requests carry it (-a<N>-); eval::fixes::get only, 0 in the list
  briefing: string | null // what Claude Code was told in the current attempt (eval::fixes::get only)
  requested_scenarios: string[] // scenarios the next proof should run, when someone named them ([] = eval picks where the pattern is most frequent)
  requested_by: string | null // "Claude Code" (a `Proof scenarios:` line in its answer) or "you" (retry from proving)
  diff_note: string | null // e.g. "222 files: 13 change code; 209 are tests, golden files, lockfiles or docs.", only when most of the diff is not code (eval::fixes::get only)
  scenario_rates?: ScenarioRate[] // per scenario of the opportunity, how often the pattern shows in CI (eval::fixes::get only)
  targeted?: TargetedScenario | null // the targeted scenario frozen when the fix started (eval::fixes::get only)
}

/** One earlier attempt of a fix. A retry, from coding or from proving, moves the fix's current result here. */
export interface Attempt {
  summary: string | null // Claude Code's final message in that attempt
  commits: { sha: string; title: string }[]
  verdict: Verdict | null
  verdict_reason: string | null
  comparison: MetricComparison | null
  by_scenario: ScenarioProof[]
  proof: NonNullable<Fix['proof']> | null // the whole proof (runs, rule, guardrails); null when it never reached one, or was recorded before history kept proofs
  error: { stage: FixStatus; message: string } | null // how it ended, when it failed
  ended_at: Iso | null
  number: number | null // its proof requests' -a<N>- number; null in records from before it was kept
  notes: string | null // the user's note that attempt ran with
  briefing: string | null // what Claude Code was told in it (eval::fixes::get only)
}

export interface FixResponse {
  fix: Fix
}

export interface FixesListResponse {
  fixes: Fix[] // newest first; `claude.log` may be empty in the list
}

export interface ApiError {
  code: string
  message: string
}
