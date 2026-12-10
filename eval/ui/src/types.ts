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
  proof: { repetitions: number; model: string; stack: string; max_scenarios: number }
  fix: { claude_bin: string; model: string | null; max_minutes: number; max_concurrent: number }
  pull_request: { enabled: boolean; draft: boolean }
}

export interface Health {
  ok: boolean
  detail: string // e.g. "logged in as ytallo", "claude 2.1.340", "/home/ubuntu/workers on main@6c296bc"
}

export interface IngestState {
  running: boolean
  last_started_at: Iso | null
  last_finished_at: Iso | null
  last_error: string | null
  runs: number // campaigns stored (baseline + proof)
  cases: number // case records stored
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
  impact: { value: number; unit: string; note: string } // estimate used for ranking, e.g. {value: 1200, unit: "tokens/case", note: "estimated"}
  scenarios: string[]
  evidence: Evidence[] // ≤ 10
  first_seen: Iso
  last_seen: Iso
  status: OpportunityStatus
  dismissed_reason: string | null
  fix_ids: string[]
}

export interface OpportunitiesResponse {
  window: { from: Iso; to: Iso; runs: number; cases: number }
  opportunities: Opportunity[] // sorted: group order reliability, efficiency, quality; then impact desc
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
  status: 'dispatching' | 'queued' | 'in_progress' | 'completed' | 'not_found'
  conclusion: string | null
  cases: number // ingested cases
}

export interface MetricComparison {
  name: string
  unit: string
  control: { mean: number | null; n: number }
  candidate: { mean: number | null; n: number }
  delta_pct: number | null // (candidate - control) / control * 100
  p_value: number | null // Mann-Whitney two-sided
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
    cost_usd: number | null // Σ known subject cost of both sides
  } | null
  verdict: Verdict | null
  verdict_reason: string | null // one sentence
  pull_request: { url: string; number: number; draft: boolean } | null
  error: { stage: FixStatus; message: string } | null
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
