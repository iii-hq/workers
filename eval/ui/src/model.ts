// Pure derivation and formatting for the eval page. No React, no host calls.
import type {
  Config,
  Fix,
  FixStatus,
  IngestState,
  Run,
  MetricComparison,
  Opportunity,
  OpportunityGroup,
  ProofSide,
  ScenarioProof,
  ScenarioRate,
  Verdict,
} from './types'

// ---------- formatting (unknown is "—" or "unknown", never 0) ----------

export const UNKNOWN = '—'

export function fmtNum(n: number | null | undefined, digits = 1): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return UNKNOWN
  // One format for big numbers everywhere: compact (1.2k, 3.4M). The exact value rides on a title (see Num).
  if (Math.abs(n) >= 1e6) return `${(n / 1e6).toFixed(1).replace(/\.0$/, '')}M`
  if (Math.abs(n) >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k`
  if (Number.isInteger(n)) return n.toLocaleString('en-US')
  return n.toLocaleString('en-US', { maximumFractionDigits: digits })
}

/** Exact count with thousands separators. */
export function fmtInt(n: number | null | undefined): string {
  return n === null || n === undefined || !Number.isFinite(n) ? UNKNOWN : n.toLocaleString('en-US')
}

/** Fixed decimals, for means that should line up (0.5, 1.0). */
export function fmtFixed(n: number | null | undefined, digits = 1): string {
  return n === null || n === undefined || !Number.isFinite(n) ? UNKNOWN : n.toFixed(digits)
}

/** "30m" becomes "30m ago"; "just now" stays. */
export function ago(relative: string): string {
  return /^\d/.test(relative) ? `${relative} ago` : relative
}

export function fmtPct(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return UNKNOWN
  const sign = n > 0 ? '+' : n < 0 ? '−' : ''
  return `${sign}${Math.abs(n).toFixed(1)}%`
}

/** One value in every case of each side, different between them: a size, not a sample, so no p. */
export function isSize(c: Pick<MetricComparison, 'control' | 'candidate'>): boolean {
  const still = (s: MetricComparison['control']) => s.n >= 3 && s.sd !== null && s.sd < 1e-9
  return still(c.control) && still(c.candidate) && c.control.mean !== null && c.candidate.mean !== null && Math.abs(c.control.mean - c.candidate.mean) >= 1e-9
}

export function fmtP(p: number | null | undefined): string {
  if (p === null || p === undefined || !Number.isFinite(p)) return UNKNOWN
  return p < 0.001 ? '< 0.001' : p.toFixed(3)
}

export function fmtUsd(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return 'unknown'
  return `$${n.toFixed(n < 1 ? 3 : 2)}`
}

/** A share (0..1) as a percentage; unknown when the total is zero. */
export function fmtShare(part: number, total: number): string {
  return total > 0 ? `${Math.round((part / total) * 100)}%` : UNKNOWN
}

/** Local-time calendar day, e.g. "Dec 10". */
export function fmtDay(iso: string | null | undefined): string {
  const d = iso ? new Date(iso) : null
  return d && !Number.isNaN(d.getTime()) ? d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' }) : UNKNOWN
}

/** Local-time day and clock, e.g. "Dec 10, 14:05". */
export function fmtDateTime(iso: string | null | undefined): string {
  const d = iso ? new Date(iso) : null
  if (!d || Number.isNaN(d.getTime())) return UNKNOWN
  const time = d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
  return `${fmtDay(iso)}, ${time}`
}

export function shortSha(sha: string | null | undefined): string {
  return sha ? sha.slice(0, 7) : UNKNOWN
}

/** `"deepseek/deepseek-flash"` stays whole; only an empty value is unknown. */
export function orUnknown(s: string | null | undefined): string {
  return s && s.trim() ? s : UNKNOWN
}

export function impactLabel(impact: Opportunity['impact']): string {
  return `≈ ${fmtNum(impact.value, 1)} ${impact.unit}`
}

/**
 * Shortens a long title at a word boundary with "…". A cut inside a «quoted excerpt» closes the quote, so the
 * excerpt stays readable instead of ending mid-word.
 */
export function shortTitle(title: string, max = 96): string {
  if (title.length <= max) return title
  const cut = title.slice(0, max)
  const space = cut.lastIndexOf(' ')
  const head = (space > max / 2 ? cut.slice(0, space) : cut).replace(/[\s,;:.\-–]+$/, '')
  const open = (head.match(/«/g) ?? []).length > (head.match(/»/g) ?? []).length
  return `${head}…${open ? '»' : ''}`
}

/** "Passed (7/10 points; the scenario sets the bar)": a case can pass with less than full marks. */
export function resultLabel(c: { passed: boolean; score: { awarded: number; possible: number } }, long = true): string {
  const word = c.passed ? 'Passed' : 'Failed'
  const score = `${c.score.awarded}/${c.score.possible}`
  return long ? `${word} (${score} points; the scenario sets the bar)` : `${word} (${score})`
}

export function originLabel(origin: string): string {
  if (origin === 'console') return 'Started from the console'
  if (origin === 'api') return 'Started by an API call'
  return `Started by ${origin}`
}

export function originShort(origin: string): string {
  return origin === 'console' ? 'from the console' : origin === 'api' ? 'by API call' : `by ${origin}`
}

// ---------- proof rigor ----------

/** Unrounded-enough mean or sd: 3 decimals under 10, 2 under 100, 1 under 1000, whole above; exact, never compact. */
export function fmtMean(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return UNKNOWN
  const a = Math.abs(n)
  const d = a === 0 ? 0 : a < 10 ? 3 : a < 100 ? 2 : a < 1000 ? 1 : 0
  // -0 (an empty sum) reads as 0
  return (n === 0 ? 0 : n).toLocaleString('en-US', { maximumFractionDigits: d })
}

export const WEAK_BASELINE = 0.25

export interface ScenarioNotes {
  weak: string | null
  common: string | null
}

/** Flags on one by_scenario row: a pattern that rarely shows up, and failures both sides share. */
export function scenarioNotes(r: ScenarioProof): ScenarioNotes {
  const weak =
    r.baseline_rate !== null && r.baseline_rate < WEAK_BASELINE
      ? 'Rarely shows the pattern in CI: weak test'
      : null
  const cFail = r.control.n - r.control.passed
  const dFail = r.candidate.n - r.candidate.passed
  const both = Math.min(cFail, dFail)
  const n = Math.max(r.control.n, r.candidate.n)
  const common =
    n > 0 && both / n >= 0.3
      ? `${both} of ${n} cases failed on both sides: the scenario's own criteria, unrelated to this change`
      : null
  return { weak, common }
}

export function pct0(share: number | null | undefined): string {
  return share === null || share === undefined ? UNKNOWN : `${Math.round(share * 100)}%`
}

/** What the proof covered, against what the pattern touches. */
export function scopeSentence(proofScenarios: number, oppScenarios: number | null, repetitions: number): string {
  const n = proofScenarios * repetitions
  const which =
    oppScenarios !== null && oppScenarios > 0
      ? `${proofScenarios} of the ${oppScenarios} scenarios where the pattern was seen (the most affected, cheapest)`
      : `${proofScenarios} scenario${proofScenarios === 1 ? '' : 's'}`
  return `This proof ran ${which}, ${repetitions} repetitions each: n = ${n} per side.`
}

export function proofRule(rule: string | null | undefined): string {
  const r = (rule ?? '').trim()
  return r && r !== '—' ? r : 'The decision rule was not recorded for this proof.'
}

/** "attempt 2" from a proof request like "eval-fx_1-a2-control". */
export function proofAttempt(request: string | null | undefined): number | null {
  const m = /-a(\d+)-/.exec(request ?? '')
  return m ? Number(m[1]) : null
}

/** The attempt number the Runs tab shows for a fix's proof (`-a<N>-` in the request), else the position after the earlier attempts. */
/** "a, b ,, c" → ["a", "b", "c"]: a comma-separated field. */
export const splitList = (s: string): string[] => s.split(',').map((x) => x.trim()).filter(Boolean)

export function attemptNumber(proof: Fix['proof'], fallback: number): number {
  return proofAttempt(proof?.control.request) ?? fallback
}

export const branchUrl = (repo: string, branch: string) => `https://github.com/${repo}/tree/${branch}`
export const compareUrl = (repo: string, base: string, branch: string) => `https://github.com/${repo}/compare/${base}...${branch}`

// ---------- reading state ----------

export type ReadingView = { tone: 'accent' | 'ghost' | 'alert' | 'ok'; text: string; blocked: string | null }

/** The one reading state every part of the page shows. A quota pause is calm, never an error. */
export function readingView(i: IngestState): ReadingView {
  switch (i.state) {
    case 'reading':
      return { tone: 'accent', text: i.message || 'Reading…', blocked: 'A read is already running.' }
    case 'paused':
      return { tone: 'ghost', text: i.message, blocked: i.message }
    case 'failed':
      return { tone: 'alert', text: `Last read failed: ${i.last_error ?? i.message}`, blocked: null }
    default:
      return { tone: 'ok', text: i.message, blocked: null }
  }
}

/** "14:05 UTC" */
export function utcClock(iso: string): string {
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? UNKNOWN : `${d.toISOString().slice(11, 16)} UTC`
}

export function quotaLine(q: IngestState['quota']): string | null {
  if (!q) return null
  return `${fmtInt(q.remaining)} of ${fmtInt(q.limit)} GitHub API calls left this hour (resets ${utcClock(q.reset_at)}); ${fmtInt(q.reserve)} kept for other tools.`
}

/** Live size of a proof from the form: scenarios × repetitions × 2 sides. Null while a value is not a whole number. */
export function proofSize(form: Record<string, string | boolean>): { scenarios: number; repetitions: number; cases: number } | null {
  const s = Number(form['proof.max_scenarios'])
  const r = Number(form['proof.repetitions'])
  if (!Number.isInteger(s) || !Number.isInteger(r) || s < 1 || r < 1) return null
  return { scenarios: s, repetitions: r, cases: s * r * 2 }
}

export function casesLabel(o: Pick<Opportunity, 'metric'>): string {
  return `${o.metric.cases_affected} of ${o.metric.cases_total} cases`
}

// ---------- opportunities ----------

export const GROUP_ORDER: OpportunityGroup[] = ['reliability', 'efficiency', 'quality']

export const GROUP_LABEL: Record<OpportunityGroup, string> = {
  reliability: 'Reliability',
  efficiency: 'Efficiency',
  quality: 'Quality',
}


export type GroupFilter = OpportunityGroup | 'all'

export interface RankedOpportunities {
  tried: Opportunity[]
  main: Opportunity[] // ranked as the backend sorts them (total desc), no caveat
  caveat: Opportunity[] // may not be Harness problems; collapsed by default
  dismissed: Opportunity[]
}

/** One ranked list. The backend already sorts it (no caveat first, then total desc); this only splits and filters. */
export function rankOpportunities(list: Opportunity[], filter: GroupFilter): RankedOpportunities {
  const shown = list.filter((o) => filter === 'all' || o.group === filter)
  // open with fixes behind it: every one ended without an improvement
  const tried = (o: Opportunity) => o.status === 'open' && (o.fix_ids?.length ?? 0) > 0
  return {
    main: shown.filter((o) => o.status !== 'dismissed' && !o.caveat && !tried(o)),
    tried: shown.filter((o) => !o.caveat && tried(o)),
    caveat: shown.filter((o) => o.status !== 'dismissed' && o.caveat),
    dismissed: shown.filter((o) => o.status === 'dismissed'),
  }
}

/** Null when the backend sent no total (older worker). */
export function totalLabel(o: Pick<Opportunity, 'total'>): string | null {
  if (!o.total) return null
  return `≈ ${fmtNum(o.total.value, 1)} ${o.total.unit} over the window`
}

/** A proof side in human words. */
export function sideStatus(s: Pick<ProofSide, 'status' | 'conclusion' | 'failure'>): string {
  const failed = (why: string | null) => (why ? `failed: ${why}` : 'failed')
  switch (s.status) {
    case 'dispatching':
      return 'starting'
    case 'queued':
      return 'queued'
    case 'in_progress':
      return 'running'
    case 'not_found':
      return 'run not found'
    case 'not dispatched':
      return 'not dispatched: the pattern is rare in these scenarios'
    case 'completed':
      return s.conclusion === 'success' && !s.failure ? 'finished' : failed(s.failure)
  }
}

const TRIED_WORD: Record<string, string> = { no_change: 'no change', regression: 'regression', inconclusive: 'inconclusive', improved: 'improved' }

/** The fix state shown on an opportunity row: running, tried (with its outcome) or fixed. Null when there is nothing to say. */
export function fixStateLine(
  o: Pick<Opportunity, 'status' | 'fix_ids'>,
  fixes: Record<string, Pick<Fix, 'status' | 'verdict'>>,
): { label: string; fixId: string; suffix: string } | null {
  const ids = o.fix_ids ?? []
  if (ids.length === 0) return null
  const last = ids[ids.length - 1]
  if (o.status === 'fixing') return { label: 'Fix running', fixId: ids.find((id) => fixes[id] && isActive(fixes[id])) ?? last, suffix: '' }
  if (o.status === 'fixed') return { label: 'Fixed', fixId: last, suffix: '' }
  if (o.status === 'open') {
    const f = fixes[last]
    const word = f ? (f.verdict ? TRIED_WORD[f.verdict] : STATUS_LABEL[f.status].toLowerCase()) : null
    return { label: 'Tried', fixId: last, suffix: word ? ` (${word})` : '' }
  }
  return null
}

export interface ProofOrigin {
  fixId: string
  side: 'control' | 'candidate' | null
  attempt: number | null
}

/** Which fix a proof campaign belongs to: the run's own link, else the request `eval-fx-<hex>-a<N>-<side>`. */
export function proofOrigin(run: Pick<Run, 'source' | 'proof' | 'request'>): ProofOrigin | null {
  if (run.source !== 'proof') return null
  const attempt = proofAttempt(run.request)
  if (run.proof) return { fixId: run.proof.fix_id, side: run.proof.side, attempt }
  const m = /^eval-fx-([0-9a-f]+)-(?:a\d+-)?(control|candidate)$/.exec(run.request ?? '')
  return m ? { fixId: `fx_${m[1]}`, side: m[2] as 'control' | 'candidate', attempt } : null
}

export const GUARDRAIL_NAMES = ['pass rate', 'mean score']

// ---------- fixes ----------

const ACTIVE: FixStatus[] = ['queued', 'preparing', 'coding', 'pushed', 'proving', 'comparing']

export const isActive = (fix: Pick<Fix, 'status'>): boolean => ACTIVE.includes(fix.status)

export const STATUS_LABEL: Record<FixStatus, string> = {
  queued: 'Queued',
  preparing: 'Preparing',
  coding: 'Claude Code working',
  pushed: 'Branch pushed',
  proving: 'Proving',
  comparing: 'Comparing',
  done: 'Done',
  failed: 'Failed',
  cancelled: 'Cancelled',
}

export const VERDICT_LABEL: Record<Verdict, string> = {
  improved: 'Improved',
  no_change: 'No change',
  regression: 'Regression',
  inconclusive: 'Inconclusive',
}

export type StepKey = 'prepare' | 'claude' | 'proof' | 'result' | 'pr'
export type StepState = 'done' | 'active' | 'failed' | 'cancelled' | 'pending' | 'skipped'

export interface TimelineStep {
  key: StepKey
  label: string
  state: StepState
  detail: string
}

const STEP_LABEL: Record<StepKey, string> = {
  prepare: 'Prepare',
  claude: 'Claude Code',
  proof: 'Proof',
  result: 'Result',
  pr: 'Pull request',
}
const STEPS: StepKey[] = ['prepare', 'claude', 'proof', 'result', 'pr']

/** The step a status (or the status a failure happened in) belongs to. `queued` precedes every step. */
function stepOf(status: FixStatus): number {
  switch (status) {
    case 'queued':
      return -1
    case 'preparing':
      return 0
    case 'coding':
      return 1
    case 'pushed':
    case 'proving':
      return 2
    case 'comparing':
      return 3
    // `done` as a failed stage means the pull request step.
    default:
      return 4
  }
}

/** Where a cancelled fix stopped, from what it has recorded. */
function reachedStep(fix: Fix): number {
  if (fix.proof) return 2
  if (fix.claude.started_at || fix.claude.session_id) return 1
  if (fix.base_sha) return 0
  return -1
}

export function stageTimeline(fix: Fix): TimelineStep[] {
  const noChange = fix.status === 'done' && fix.verdict === 'no_change' && fix.commits.length === 0
  let cursor: number // index of the step that is current (active/failed/cancelled); steps before it are done
  let endState: StepState = 'active'
  if (fix.status === 'done') {
    cursor = STEPS.length
  } else if (fix.status === 'failed') {
    cursor = stepOf(fix.error?.stage ?? 'failed')
    endState = 'failed'
  } else if (fix.status === 'cancelled') {
    cursor = reachedStep(fix)
    endState = 'cancelled'
  } else {
    cursor = stepOf(fix.status)
  }

  const claudeBits = [
    fix.claude.num_turns !== null ? `${fix.claude.num_turns} turns` : null,
    fix.commits.length ? `${fix.commits.length} commit${fix.commits.length === 1 ? '' : 's'}` : null,
  ].filter(Boolean)

  const details: Record<StepKey, string> = {
    prepare: fix.branch ? `${fix.branch}${fix.base_sha ? ` from ${shortSha(fix.base_sha)}` : ''}` : 'Creates a worktree from origin/main',
    claude: claudeBits.length ? claudeBits.join(', ') : 'Edits the code in the worktree',
    proof: fix.proof
      ? `Control ${sideStatus(fix.proof.control)}, candidate ${sideStatus(fix.proof.candidate)}`
      : 'Runs the same E2E with the base and the fixed harness',
    result: fix.verdict ? VERDICT_LABEL[fix.verdict] : 'Compares the metric and the guardrails',
    pr: fix.pull_request ? `#${fix.pull_request.number}${fix.pull_request.draft ? ' (draft)' : ''}` : 'Opens a pull request for review',
  }

  return STEPS.map((key, i) => {
    let state: StepState
    if (i < cursor) state = 'done'
    else if (i === cursor) state = endState
    else state = 'pending'
    // A fix that ended without code never proves or opens a PR; one that ended without a PR never opened one.
    if (fix.status === 'done' && !fix.pull_request && key === 'pr') state = 'skipped'
    if (noChange && (key === 'proof' || key === 'result')) state = 'skipped'
    let detail = details[key]
    if (state === 'failed' && fix.error) detail = fix.error.message
    if (state === 'skipped') detail = key === 'pr' ? 'No pull request opened' : 'Nothing to prove: no commits'
    if (state === 'cancelled') detail = 'Cancelled here'
    return { key, label: STEP_LABEL[key], state, detail }
  })
}

function comparisonSentence(c: MetricComparison): string {
  if (c.delta_pct === null || c.control.mean === null || c.candidate.mean === null) {
    return `${c.name} could not be compared`
  }
  const dir = c.delta_pct < 0 ? 'fell' : c.delta_pct > 0 ? 'rose' : 'did not change'
  const move = c.delta_pct === 0 ? dir : `${dir} ${Math.abs(c.delta_pct).toFixed(1)}%`
  return `${c.name} ${move} (mean ${fmtNum(c.control.mean)} to ${fmtNum(c.candidate.mean)} ${c.unit}, p = ${fmtP(c.p_value)})`
}

/** The verdict as one plain sentence. Null while there is no verdict yet. */
export function verdictSentence(fix: Fix): string | null {
  if (!fix.verdict) return null
  if (fix.verdict_reason?.trim()) return fix.verdict_reason.trim()
  const c = fix.proof?.comparison ?? null
  const failed = (fix.proof?.guardrails ?? []).filter((g) => !g.ok).map((g) => g.name)
  switch (fix.verdict) {
    case 'improved':
      return c ? `Improved: ${comparisonSentence(c)}, and no guardrail got worse.` : 'Improved.'
    case 'regression':
      if (failed.length) return `Regression: ${failed.join(' and ')} got worse.`
      return c ? `Regression: ${comparisonSentence(c)}.` : 'Regression.'
    case 'no_change':
      if (fix.commits.length === 0) return 'Claude Code made no change to the repository.'
      return c ? `No clear change: ${comparisonSentence(c)}.` : 'No clear change.'
    case 'inconclusive': {
      const side = fix.proof ? `control ${fix.proof.control.cases} cases, candidate ${fix.proof.candidate.cases} cases` : 'no proof'
      return `Inconclusive: a side is incomplete (${side}).`
    }
  }
}

/** What to do about a finished fix, in one sentence. Null while it runs. */
export function nextStep(fix: Fix): string | null {
  if (isActive(fix)) return null
  if (fix.error) return `Retry from ${RETRY_LABEL[retryOptions(fix)[0] ?? 'coding']} below once the cause is fixed.`
  if (fix.status === 'cancelled') return 'Retry below to pick it up where it stopped.'
  switch (fix.verdict) {
    case 'improved':
      return fix.pull_request
        ? `Review pull request #${fix.pull_request.number} like any other: the proof is in its description. eval never merges.`
        : 'Open the pull request below when you want it reviewed.'
    case 'no_change':
      return fix.commits.length === 0
        ? "Claude Code found nothing to change; its reasoning is below. Retry with a note if you disagree, or dismiss the opportunity."
        : 'Retry from Claude Code with a note on what to try instead, or dismiss the opportunity. If the change stands on its own, open the PR anyway and let review decide.'
    case 'inconclusive':
      return 'Retry the proof on scenarios where the pattern happens more often (listed with their rates below), or raise the repetitions in Settings.'
    case 'regression':
      return 'Retry from Claude Code with a note on what got worse, or drop it.'
    default:
      return null
  }
}

/** A verdict reason as its first sentence and the rest, so the headline stays one line of thought. */
export function splitReason(text: string): [string, string] {
  let depth = 0
  for (let i = 0; i < text.length - 1; i++) {
    const ch = text[i]
    if (ch === '(') depth++
    else if (ch === ')') depth = Math.max(0, depth - 1)
    else if (ch === '.' && depth === 0 && text[i + 1] === ' ') return [text.slice(0, i + 1), text.slice(i + 2).trim()]
  }
  return [text, '']
}

/** Guardrails that came out lower on the candidate, even within their tolerance. */
export function slipped(fix: Pick<Fix, 'proof'>): string[] {
  return slips(fix).map((g) => g.name)
}

function slips(fix: Pick<Fix, 'proof'>) {
  return (fix.proof?.guardrails ?? []).filter((g) => g.control !== null && g.candidate !== null && g.candidate < g.control)
}

/** "Guardrails: pass rate 1.00 → 1.00, mean score 0.98 → 0.91 (lower, …)": the numbers next to the verdict, and what "held" hides. */
export function guardrailLine(fix: Pick<Fix, 'proof'>): string | null {
  const g = fix.proof?.guardrails ?? []
  if (!g.length) return null
  const lower = slips(fix)
  const each = g.map((x) =>
    x.control === null || x.candidate === null
      ? `${x.name} unknown`
      : `${x.name} ${x.control.toFixed(2)} → ${x.candidate.toFixed(2)}${x.ok && lower.includes(x) ? ' (lower, within the one-case tolerance)' : ''}`,
  )
  const warn = g.some((x) => x.ok && lower.includes(x))
  return `Guardrails: ${each.join(', ')}.${warn ? ' Look at what failed before trusting it.' : ''}`
}

/** "mean score 0.98 → 0.91, within one case": a guardrail that held only by its tolerance, for a one-line row. */
export function slipLine(fix: Pick<Fix, 'proof'>): string | null {
  const s = slips(fix).filter((g) => g.ok)
  return s.length ? `${s.map((g) => `${g.name} ${g.control!.toFixed(2)} → ${g.candidate!.toFixed(2)}`).join(', ')}, within one case` : null
}

/** The median cost of finished fixes, so the fix button can say what one costs before it is pressed. */
export function typicalCost(fixes: Fix[]): { claude: number | null; proof: number | null } {
  const median = (xs: number[]) => {
    if (!xs.length) return null
    const s = [...xs].sort((a, b) => a - b)
    return s.length % 2 ? s[(s.length - 1) / 2] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2
  }
  const done = fixes.filter((f) => !isActive(f))
  return {
    claude: median(done.map((f) => f.claude.cost_usd ?? 0).filter((c) => c > 0)),
    proof: median(done.map((f) => f.proof?.cost_usd ?? 0).filter((c) => c > 0)),
  }
}

/** What guardrails that never failed rule out: no failure in n cases only excludes a regression failing about 3/n of cases. */
export function smokeNote(guardrails: { name: string; candidate: number | null; ok: boolean }[], n: number): string | null {
  const pass = guardrails.find((g) => g.name === 'pass rate')
  if (!pass || !pass.ok || n <= 0 || (pass.candidate ?? 0) < 1) return null
  return `A smoke check, not a measure of behavior: no failure in ${n} candidate cases rules out only a regression that fails about ${Math.min(100, Math.round(300 / n))}% of cases or more. Judge behavior by the diff and its tests.`
}

export type RetryFrom = 'coding' | 'proving' | 'pull_request'

export const RETRY_LABEL: Record<RetryFrom, string> = {
  coding: 'Claude Code',
  proving: 'Proof',
  pull_request: 'Pull request',
}

/** Stages a finished fix can be retried from, with the most likely one first. */
export function retryOptions(fix: Fix): RetryFrom[] {
  if (isActive(fix)) return []
  const all: RetryFrom[] = ['coding']
  if (fix.commits.length > 0) all.push('proving')
  if (fix.verdict && !fix.pull_request) all.push('pull_request')
  const stage = fix.error ? stepOf(fix.error.stage) : fix.status === 'cancelled' ? reachedStep(fix) : -1
  const likely: RetryFrom = stage >= 4 ? 'pull_request' : stage >= 2 ? 'proving' : 'coding'
  return all.includes(likely) ? [likely, ...all.filter((s) => s !== likely)] : all
}

/** "Open PR anyway": a finished proof whose verdict is not improved, with code to propose and no PR yet. */
export function canOpenPrAnyway(fix: Fix): boolean {
  return fix.status === 'done' && !fix.pull_request && fix.commits.length > 0 && fix.verdict !== null && fix.verdict !== 'improved'
}

function shellQuote(s: string): string {
  return /^[\w@%+=:,./~-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`
}

/** The terminal command that continues the Claude Code session; null until both parts exist. */
export function resumeCommand(fix: Pick<Fix, 'worktree' | 'claude'>): string | null {
  if (!fix.worktree || !fix.claude.session_id) return null
  return `cd ${shellQuote(fix.worktree)} && claude --resume ${shellQuote(fix.claude.session_id)}`
}

// ---------- settings ----------

export type FieldKind = 'text' | 'optional' | 'int' | 'bool' | 'list' | 'nullable'

export interface FieldDef {
  id: string
  path: [string] | [string, string]
  kind: FieldKind
  section: 'Repositories' | 'Reading' | 'Proof' | 'Claude Code' | 'Pull request'
  label: string
  description: string
}

export const FIELDS: FieldDef[] = [
  { id: 'repo_path', path: ['repo_path'], kind: 'text', section: 'Repositories', label: 'Local checkout', description: 'Path of the iii-hq/workers clone on this machine. Fixes get a worktree from its origin/main.' },
  { id: 'workers_repo', path: ['workers_repo'], kind: 'text', section: 'Repositories', label: 'Workers repository', description: 'owner/name that receives the pull requests.' },
  { id: 'e2e_repo', path: ['e2e_repo'], kind: 'text', section: 'Repositories', label: 'E2E repository', description: 'owner/name whose CI campaigns are read and where proofs run.' },
  { id: 'e2e_workflow', path: ['e2e_workflow'], kind: 'text', section: 'Repositories', label: 'E2E workflow', description: 'Workflow file that produces the campaigns.' },
  { id: 'ingest.enabled', path: ['ingest', 'enabled'], kind: 'bool', section: 'Reading', label: 'Read automatically', description: 'Look for new campaigns on a schedule. “Read now” works either way.' },
  { id: 'ingest.every_minutes', path: ['ingest', 'every_minutes'], kind: 'int', section: 'Reading', label: 'Every (minutes)', description: 'How often new campaigns are looked for.' },
  { id: 'ingest.days', path: ['ingest', 'days'], kind: 'int', section: 'Reading', label: 'Window (days)', description: 'Only campaigns from the last N days are read and analyzed. A longer window means more GitHub API calls and more stored data (about 70 KB per case).' },
  { id: 'ingest.max_runs', path: ['ingest', 'max_runs'], kind: 'int', section: 'Reading', label: 'New campaigns per read', description: 'Upper bound for one read. Each new campaign costs about 1 GitHub API call, plus 1 per case artifact.' },
  { id: 'ingest.suites', path: ['ingest', 'suites'], kind: 'list', section: 'Reading', label: 'Only these suites', description: 'Comma-separated suite names. Empty reads every suite.' },
  { id: 'ingest.max_downloads', path: ['ingest', 'max_downloads'], kind: 'int', section: 'Reading', label: 'Downloads per read', description: 'Case artifacts downloaded in one read; the next read continues.' },
  { id: 'ingest.api_reserve', path: ['ingest', 'api_reserve'], kind: 'int', section: 'Reading', label: 'GitHub API reserve', description: 'A read stops while fewer GitHub API calls than this are left this hour. The quota belongs to the whole account, so leave room for other tools.' },
  { id: 'proof.repetitions', path: ['proof', 'repetitions'], kind: 'int', section: 'Proof', label: 'Repetitions per scenario', description: 'More repetitions make the comparison stronger and cost more E2E cases and model tokens.' },
  { id: 'proof.max_scenarios', path: ['proof', 'max_scenarios'], kind: 'int', section: 'Proof', label: 'Scenarios per proof', description: 'A proof runs at most this many of the scenarios where the pattern was seen: the most affected first, cheaper ones among equals.' },
  { id: 'proof.model', path: ['proof', 'model'], kind: 'text', section: 'Proof', label: 'Model', description: 'provider/model both sides run with.' },
  { id: 'proof.stack', path: ['proof', 'stack'], kind: 'text', section: 'Proof', label: 'Stack', description: 'Name of the stacks/<name>.yaml file in the E2E repository.' },
  { id: 'proof.spec_runner_commit', path: ['proof', 'spec_runner_commit'], kind: 'optional', section: 'Proof', label: 'Targeted scenario runner commit', description: 'The harness-e2e commit that runs targeted scenarios, pinned in the stack of their probes and proofs. Empty runs the version the stack names.' },
  { id: 'proof.spec_workflow_ref', path: ['proof', 'spec_workflow_ref'], kind: 'optional', section: 'Proof', label: 'Targeted scenario workflow ref', description: 'The harness-e2e branch or tag a dispatch with a targeted scenario runs its workflow from. Empty uses the default branch.' },
  { id: 'fix.claude_bin', path: ['fix', 'claude_bin'], kind: 'text', section: 'Claude Code', label: 'Claude Code command', description: 'The executable that runs the official Claude Code CLI.' },
  { id: 'fix.model', path: ['fix', 'model'], kind: 'nullable', section: 'Claude Code', label: 'Model', description: 'Empty uses the CLI default.' },
  { id: 'fix.max_minutes', path: ['fix', 'max_minutes'], kind: 'int', section: 'Claude Code', label: 'Time limit (minutes)', description: 'Claude Code is stopped after this long. A stopped session keeps its worktree and branch, and nothing is billed beyond the subscription.' },
  { id: 'fix.max_concurrent', path: ['fix', 'max_concurrent'], kind: 'int', section: 'Claude Code', label: 'Fixes at once', description: 'Each fix is one Claude Code session on this machine’s subscription. More fixes wait in the queue.' },
  { id: 'fix.min_free_gb', path: ['fix', 'min_free_gb'], kind: 'int', section: 'Claude Code', label: 'Free disk needed (GB)', description: 'A fix does not start below this much free disk: Claude Code builds and tests the Harness, about 40 GB. Build output is removed when the session ends.' },
  { id: 'pull_request.enabled', path: ['pull_request', 'enabled'], kind: 'bool', section: 'Pull request', label: 'Open pull requests', description: 'Only when the proof says improved. Nothing is ever merged by the eval.' },
  { id: 'pull_request.draft', path: ['pull_request', 'draft'], kind: 'bool', section: 'Pull request', label: 'As draft', description: 'Recommended: a draft is not ready for review until a person says so.' },
]

export type FormValue = string | boolean
export type ConfigForm = Record<string, FormValue>

function read(config: Config, path: FieldDef['path']): unknown {
  const root = config as unknown as Record<string, Record<string, unknown>>
  return path.length === 1 ? (config as unknown as Record<string, unknown>)[path[0]] : root[path[0]][path[1]]
}

function toForm1(kind: FieldKind, v: unknown): FormValue {
  if (kind === 'bool') return Boolean(v)
  if (kind === 'list') return Array.isArray(v) ? v.join(', ') : ''
  return v === null || v === undefined ? '' : String(v)
}

export function toForm(config: Config): ConfigForm {
  return Object.fromEntries(FIELDS.map((f) => [f.id, toForm1(f.kind, read(config, f.path))]))
}

function fromForm1(f: FieldDef, v: FormValue): { value: unknown } | { error: string } {
  switch (f.kind) {
    case 'bool':
      return { value: v === true }
    case 'int': {
      const s = String(v).trim()
      const n = Number(s)
      return s !== '' && Number.isInteger(n) && n >= 1 ? { value: n } : { error: 'Enter a whole number, 1 or more.' }
    }
    case 'list':
      return { value: String(v).split(',').map((s) => s.trim()).filter(Boolean) }
    case 'nullable':
      return { value: String(v).trim() === '' ? null : String(v).trim() }
    case 'text': {
      const s = String(v).trim()
      return s ? { value: s } : { error: 'Required.' }
    }
    case 'optional':
      return { value: String(v).trim() }
  }
}

/** Only the fields whose value differs from the saved config, as a nested partial config, plus per-field errors. */
export function configPatch(
  config: Config,
  form: ConfigForm,
): { patch: Record<string, unknown>; errors: Record<string, string> } {
  const patch: Record<string, Record<string, unknown> | unknown> = {}
  const errors: Record<string, string> = {}
  for (const f of FIELDS) {
    const parsed = fromForm1(f, form[f.id])
    if ('error' in parsed) {
      errors[f.id] = parsed.error
      continue
    }
    if (JSON.stringify(parsed.value) === JSON.stringify(read(config, f.path))) continue
    if (f.path.length === 1) patch[f.path[0]] = parsed.value
    else {
      const group = (patch[f.path[0]] ?? {}) as Record<string, unknown>
      group[f.path[1]] = parsed.value
      patch[f.path[0]] = group
    }
  }
  return { patch, errors }
}

/** What to warn about before a proof runs on these scenarios: ones where the
 *  pattern is rare in CI (under 10%), and ones that aren't the opportunity's. */
export function scenarioWarnings(names: string[], rates: { scenario: string; rate: number | null; cases: number; detectable_drop?: number | null }[], max?: number): string[] {
  if (!rates.length) return []
  const out: string[] = []
  const unknown = names.filter((n) => !rates.some((r) => r.scenario === n))
  if (unknown.length) out.push(`${unknown.join(', ')} ${unknown.length === 1 ? "isn't" : "aren't"} among the opportunity's scenarios, so the proof leaves ${unknown.length === 1 ? 'it' : 'them'} out.`)
  const known = names.filter((n) => !unknown.includes(n))
  if (max && known.length > max) out.push(`A proof runs ${max} scenario${max === 1 ? '' : 's'} (Settings › Proof › Scenarios per proof): ${known.slice(max).join(', ')} would be left out. Raise the setting or name fewer.`)
  const weak = rates.filter((r) => names.includes(r.scenario) && r.rate !== null && r.rate < 0.1)
  if (weak.length) out.push(`The pattern shows in under 10% of CI cases of ${weak.map((r) => `${r.scenario} (${Math.round((r.rate ?? 0) * 100)}% of ${r.cases})`).join(', ')}: the proof will likely see no difference there.`)
  const blind = rates.filter((r) => names.includes(r.scenario) && (r.detectable_drop ?? 0) >= 1)
  if (blind.length) out.push(`In ${blind.map((r) => r.scenario).join(', ')} the metric varies so much in CI that, alone and at the configured repetitions, even removing it entirely would not reliably show: name more scenarios or raise proof.repetitions.`)
  return out
}

/** Whether the CI scenarios can't show the effect, so a targeted scenario is worth writing: the pattern is rare in all of them, or no proof at the configured repetitions could show it halved. */
export function wantsTargeted(rates: ScenarioRate[]): boolean {
  const known = rates.filter((r) => r.rate != null)
  if (known.length && known.every((r) => (r.rate ?? 0) < 0.1)) return true
  const p = combinedPower(defaultProofScenarios(rates), rates)
  return p ? p.drop > 0.5 : rates.length > 0
}

/** One line for a targeted scenario's probe: what it showed on the control. */
export function probeLine(p: { values: number[]; mean?: number | null; sd?: number | null; rate?: number | null; repetitions_needed?: number | null } | null | undefined): string | null {
  if (!p || !p.values.length) return null
  const shows = p.values.filter((v) => v > 0).length
  return `On the control: the pattern in ${shows} of ${p.values.length} cases, mean ${(p.mean ?? 0).toFixed(2)}, sd ${(p.sd ?? 0).toFixed(2)}${p.repetitions_needed ? `; ${Math.min(p.repetitions_needed, 10)} repetitions per side show it halved` : ''}.`
}

/** The first paragraph of a Claude Code summary, without Markdown emphasis, at most 400 characters. */
export function firstParagraph(text: string): string {
  const p = (text.trim().split(/\n\s*\n/)[0] ?? '').replace(/\*\*|__|`/g, '').trim()
  return p.length > 400 ? `${p.slice(0, 399).replace(/\s+\S*$/, '')}…` : p
}

export interface PowerNote {
  scenarios: string[]
  perSide: number // cases per side at the configured repetitions
  drop: number // smallest reliably shown drop, as a share of the CI mean
  fullPerSide: number // cases per side to show the pattern gone entirely
  halfPerSide: number // cases per side to show it halved
  repsNeeded: number // proof.repetitions that gets there with these scenarios
  repetitions: number
}

/** Power of a proof on these scenarios, before it runs: the same estimate the
 *  proof uses (p ≤ 0.10 two-sided, 80% power, pooled CI spread). Scenarios
 *  without a CI spread are left out; null when none has one. */
export function combinedPower(names: string[], rates: ScenarioRate[]): PowerNote | null {
  const known = rates.filter((r) => names.includes(r.scenario) && r.ci_mean != null && r.ci_sd != null && (r.ci_mean ?? 0) > 0)
  const reps = known[0]?.repetitions ?? 0
  if (!known.length || reps <= 0) return null
  const k = known.length
  const mean = known.reduce((a, r) => a + (r.ci_mean ?? 0), 0) / k
  const sd = Math.sqrt(known.reduce((a, r) => a + (r.ci_sd ?? 0) ** 2, 0) / k)
  const perSide = reps * k
  const mde = 2.487 * sd * Math.sqrt(2 / perSide)
  const fullPerSide = Math.ceil(2 * ((2.487 * sd) / mean) ** 2)
  const halfPerSide = Math.ceil(2 * ((2.487 * sd) / (mean / 2)) ** 2)
  return { scenarios: known.map((r) => r.scenario), perSide, drop: mde / mean, fullPerSide, halfPerSide, repsNeeded: Math.ceil(fullPerSide / k), repetitions: reps }
}

/** Without named scenarios: the ones eval would favour, where the pattern is most frequent (with a CI spread). */
export function defaultProofScenarios(rates: ScenarioRate[], max = 2): string[] {
  return [...rates]
    .filter((r) => r.ci_mean != null && r.ci_sd != null && (r.rate ?? 0) >= 0.1)
    .sort((a, b) => (b.rate ?? 0) - (a.rate ?? 0))
    .slice(0, max)
    .map((r) => r.scenario)
}

// ---------- short titles, the verdict as a number, home ----------

const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)

/** "remote error (invocation_failed): serialization error" → "serialization error". */
function shortError(sig: string): string {
  const s = sig.replace(/^remote error \([^)]*\):\s*/, '')
  if (/^did not run: its arguments are not valid JSON/.test(s)) return 'arguments not valid JSON'
  if (/^did not run: its arguments stopped before/.test(s)) return 'arguments cut off'
  const path = /^(?:\S*\/)?([^\s/:]+): not found/.exec(s)
  if (path) return `${path[1]} not found`
  return shortTitle(s, 48)
}

/**
 * A name a person can scan, from the one-sentence title the backend writes:
 * "`shell` calls fail with «remote error (invocation_failed): serialization error» in 40 of 513 cases" → "Shell: serialization error".
 * The full sentence stays one line below it.
 */
export function humanTitle(title: string): string {
  const call = /^`([^`]+)` calls fail with «(.+?)»/.exec(title) ?? /^(E2E fixture) functions fail with «(.+?)»/.exec(title)
  if (call) return `${call[1].includes('::') ? call[1] : cap(call[1])}: ${shortError(call[2])}`
  const notice = /^The `([^`]+)` notice\b/.exec(title)
  if (notice) return `${cap(notice[1].replace(/^hook:/, '').replace(/_/g, '-'))} notice`
  const repeat = /^`([^`]+)` is called again with identical arguments/.exec(title)
  if (repeat) return `${repeat[1]}: repeated identical calls`
  if (/^Contracts already in context are fetched again/.test(title)) return 'Contracts fetched again'
  if (/^The first step sends \S+ uncached input tokens/.test(title)) return 'First step misses the cache'
  const crit = /^Criterion `([^`]+)` fails/.exec(title)
  if (crit) return `Criterion ${crit[1]} fails`
  const head = title.replace(/ in \d[\d,]* of \d[\d,]* .*$/, '').replace(/^The /, '').replace(/ \([^)]*\)/g, '').replace(/`/g, '')
  return cap(shortTitle(head, 60))
}

const METRIC_LABEL: [RegExp, string][] = [
  [/^notice_chars(_by_kind\[.*\])?$/, 'notice size'],
  [/^errors_by_signature\[/, 'errors'],
  [/^call_errors$/, 'call errors'],
  [/^prefix_changes$/, 'prefix changes'],
  [/^repeated_calls$/, 'repeated calls'],
  [/^first_step_uncached$/, 'uncached first step'],
]

/** "notice_chars_by_kind[hook:memory]" → "notice size"; the exact name stays in the details. */
export function metricLabel(name: string): string {
  return METRIC_LABEL.find(([re]) => re.test(name))?.[1] ?? name.replace(/\[.*$/, '').replace(/_/g, ' ')
}

/** "−27%", "−3.9%", "+0.4%": whole percents from 10 up. */
export function signedPct(n: number): string {
  const a = Math.abs(n)
  const v = a >= 10 ? Math.round(a).toString() : a.toFixed(1).replace(/\.0$/, '')
  return `${n < 0 ? '−' : n > 0 ? '+' : ''}${v}%`
}

/** "−27% notice size · 622 → 454 chars per case": the verdict as a number, null until compared. */
export function verdictNumber(fix: Pick<Fix, 'proof'>): string | null {
  const c = fix.proof?.comparison
  if (!c || c.delta_pct === null || c.control.mean === null || c.candidate.mean === null) return null
  return `${signedPct(c.delta_pct)} ${metricLabel(c.name)} · ${fmtMean(c.control.mean)} → ${fmtMean(c.candidate.mean)} ${c.unit.replace(/\/case$/, ' per case')}`
}

/** The one line under the number: why no test is needed, or the p and its test. */
export function verdictNote(fix: Pick<Fix, 'proof'>): string | null {
  const c = fix.proof?.comparison
  if (!c) return null
  if (isSize(c)) return 'The same value in every case of each side, so no test is needed.'
  return c.p_value === null ? null : `p ${fmtP(c.p_value)}, ${c.test}.`
}

export interface NeedsYou {
  review: Fix[] // a pull request is open: review it, or close it
  failed: Fix[] // failed or cancelled in the last 7 days, not retried by a newer fix
  running: Fix[]
  worth: Opportunity[] // the biggest open ones nobody tried yet
}

const WEEK_MS = 7 * 86_400_000

export function needsYou(fixes: Fix[], opps: Opportunity[], now = Date.now()): NeedsYou {
  const newer = (f: Fix) => fixes.some((g) => g.id !== f.id && f.opportunity_id !== null && g.opportunity_id === f.opportunity_id && g.created_at > f.created_at)
  return {
    // improved first: those are the ones ready to merge
    review: fixes
      .filter((f) => !isActive(f) && f.pull_request !== null && (f.pull_request.state ?? 'open') === 'open')
      .sort((a, b) => Number(b.verdict === 'improved') - Number(a.verdict === 'improved')),
    failed: fixes.filter((f) => (f.status === 'failed' || f.status === 'cancelled') && now - Date.parse(f.updated_at) < WEEK_MS && !newer(f)),
    running: fixes.filter(isActive),
    worth: opps.filter((o) => o.status === 'open' && !o.caveat && o.fix_ids.length === 0).slice(0, 3),
  }
}

/** Fixes started in the last 7 days, by how they ended. */
export function weekCounts(fixes: Fix[], now = Date.now()): { fixes: number } & Record<Verdict, number> {
  const week = fixes.filter((f) => now - Date.parse(f.created_at) < WEEK_MS)
  const n = (v: Verdict) => week.filter((f) => f.verdict === v).length
  return { fixes: week.length, improved: n('improved'), no_change: n('no_change'), inconclusive: n('inconclusive'), regression: n('regression') }
}

/** Steps done out of five, and the one running now, for a progress bar. */
export function progress(fix: Fix): { done: number; total: number; step: string | null } {
  const steps = stageTimeline(fix)
  return { done: steps.filter((s) => s.state === 'done').length, total: steps.length, step: steps.find((s) => s.state === 'active')?.label ?? null }
}

/** Beeswarm rows: the level (0, 1, −1, 2…) of each x so no two marks closer than `step` share one. */
export function swarm(xs: number[], step: number): number[] {
  const placed: [number, number][] = []
  return xs.map((x) => {
    for (let k = 0; ; k++) {
      const level = k === 0 ? 0 : Math.ceil(k / 2) * (k % 2 ? 1 : -1)
      if (placed.every(([px, pl]) => pl !== level || Math.abs(x - px) >= step)) {
        placed.push([x, level])
        return level
      }
    }
  })
}

/** A round axis around the values: 1, 2, 2.5 or 5 × 10ⁿ apart. */
export function axis(values: number[]): { lo: number; hi: number; ticks: number[] } {
  let lo = Math.min(...values)
  let hi = Math.max(...values)
  if (lo === hi) {
    const pad = Math.max(Math.abs(lo) * 0.1, 1)
    lo -= pad
    hi += pad
  }
  const raw = (hi - lo) / 4
  const mag = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? 10 * mag
  const a = Math.floor(lo / step) * step
  const b = Math.ceil(hi / step) * step
  const ticks: number[] = []
  for (let t = a; t <= b + step / 2; t += step) ticks.push(Number(t.toFixed(10)))
  return { lo: a, hi: b, ticks }
}
