import { describe, expect, it } from 'vitest'
import {
  probeLine,
  wantsTargeted,
  smokeNote,
  canOpenPrAnyway,
  splitList,
  scenarioWarnings,
  combinedPower,
  defaultProofScenarios,
  firstParagraph,
  configPatch,
  ago,
  fixStateLine,
  proofOrigin,
  branchUrl,
  compareUrl,
  fmtMean,
  proofAttempt,
  proofRule,
  scenarioNotes,
  scopeSentence,
  originLabel,
  proofSize,
  quotaLine,
  readingView,
  resultLabel,
  shortTitle,
  impactLabel,
  fmtFixed,
  fmtInt,
  fmtNum,
  fmtP,
  fmtPct,
  attemptNumber,
  fmtUsd,
  rankOpportunities,
  sideStatus,
  totalLabel,
  resumeCommand,
  retryOptions,
  stageTimeline,
  toForm,
  verdictSentence,
  nextStep,
  slipped,
  isSize,
  guardrailLine,
  splitReason,
  typicalCost,
  humanTitle,
  metricLabel,
  signedPct,
  verdictNumber,
  verdictNote,
  needsYou,
  weekCounts,
  progress,
  swarm,
  axis,
  slipLine,
} from './model'
import type { Config, Fix, IngestState, Opportunity } from './types'

const fix = (over: Partial<Fix> = {}): Fix => ({
  id: 'fx_1a2b3c4d',
  opportunity_id: null,
  objective: 'Cut repeated calls',
  notes: null,
  origin: 'console',
  status: 'queued',
  stage_detail: '',
  created_at: '2026-12-10T00:00:00Z',
  updated_at: '2026-12-10T00:00:00Z',
  base_sha: null,
  branch: null,
  worktree: null,
  claude: { session_id: null, started_at: null, ended_at: null, num_turns: null, cost_usd: null, summary: null, log: [] },
  commits: [],
  diff_stat: null,
  changed_paths: [],
  proof: null,
  verdict: null,
  verdict_reason: null,
  pull_request: null,
  pr_preview: null,
  error: null,
  attempts: [],
  attempt: 1,
  briefing: null,
  requested_scenarios: [],
  requested_by: null,
  diff_note: null,
  ...over,
})

const states = (f: Fix) => stageTimeline(f).map((s) => s.state)

describe('formatting unknowns', () => {
  it('never turns an unknown into zero', () => {
    expect(fmtNum(null)).toBe('—')
    expect(fmtNum(undefined)).toBe('—')
    expect(fmtNum(0)).toBe('0')
    expect(fmtPct(null)).toBe('—')
    expect(fmtP(null)).toBe('—')
    expect(fmtUsd(null)).toBe('unknown')
  })
  it('formats known values', () => {
    expect(fmtNum(999)).toBe('999')
    expect(fmtNum(1234)).toBe('1.2k')
    expect(fmtNum(12500)).toBe('12.5k')
    expect(fmtNum(3400000)).toBe('3.4M')
    expect(fmtNum(0.456)).toBe('0.5')
    expect(fmtPct(-32.46)).toBe('−32.5%')
    expect(fmtPct(4)).toBe('+4.0%')
    expect(fmtP(0.0004)).toBe('< 0.001')
    expect(fmtP(0.0345)).toBe('0.035')
    expect(fmtUsd(0.1234)).toBe('$0.123')
    expect(fmtInt(50800)).toBe('50,800')
    expect(fmtInt(null)).toBe('—')
    expect(fmtFixed(1, 1)).toBe('1.0')
    expect(fmtFixed(null)).toBe('—')
    expect(ago('30m')).toBe('30m ago')
    expect(ago('just now')).toBe('just now')
  })
})

describe('stageTimeline', () => {
  it('marks earlier steps done and the current one active', () => {
    expect(states(fix({ status: 'coding' }))).toEqual(['done', 'active', 'pending', 'pending', 'pending'])
    expect(states(fix({ status: 'proving' }))).toEqual(['done', 'done', 'active', 'pending', 'pending'])
    expect(states(fix({ status: 'comparing' }))).toEqual(['done', 'done', 'done', 'active', 'pending'])
  })
  it('queued has nothing active', () => {
    expect(states(fix({ status: 'queued' }))).toEqual(['pending', 'pending', 'pending', 'pending', 'pending'])
  })
  it('puts the failure at the stage in the error and shows its message', () => {
    const f = fix({ status: 'failed', error: { stage: 'proving', message: 'E2E run not found' } })
    expect(states(f)).toEqual(['done', 'done', 'failed', 'pending', 'pending'])
    expect(stageTimeline(f)[2].detail).toBe('E2E run not found')
  })
  it('a failure after the verdict is a pull request failure', () => {
    expect(states(fix({ status: 'failed', error: { stage: 'done', message: 'gh failed' } }))).toEqual([
      'done', 'done', 'done', 'done', 'failed',
    ])
  })
  it('a finished fix with a PR is all done; without one the PR step is skipped', () => {
    const pr = { url: 'https://github.com/x/y/pull/1', number: 1, draft: true }
    expect(states(fix({ status: 'done', verdict: 'improved', commits: [{ sha: 'a', title: 't' }], pull_request: pr }))).toEqual([
      'done', 'done', 'done', 'done', 'done',
    ])
    expect(states(fix({ status: 'done', verdict: 'no_change', commits: [{ sha: 'a', title: 't' }] }))[4]).toBe('skipped')
  })
  it('no commits means nothing to prove', () => {
    expect(states(fix({ status: 'done', verdict: 'no_change' }))).toEqual(['done', 'done', 'skipped', 'skipped', 'skipped'])
  })
  it('a cancelled fix stops where it had got to', () => {
    const f = fix({ status: 'cancelled', base_sha: 'abc', claude: { ...fix().claude, started_at: '2026-12-10T00:01:00Z' } })
    expect(states(f)).toEqual(['done', 'cancelled', 'pending', 'pending', 'pending'])
  })
})

describe('typicalCost and slipped', () => {
  it('takes the median of finished fixes, skipping running ones and zeros', () => {
    const f = (c: number, p: number | null, status: Fix['status'] = 'done') =>
      fix({ status, claude: { ...fix().claude, cost_usd: c }, proof: p === null ? null : ({ cost_usd: p } as Fix['proof']) })
    expect(typicalCost([f(1, 1.5), f(2, 19), f(0.5, null), f(9, 9, 'coding')])).toEqual({ claude: 1, proof: 10.25 })
    expect(typicalCost([])).toEqual({ claude: null, proof: null })
  })
  it('names a guardrail that fell within its tolerance', () => {
    const proof = { guardrails: [{ name: 'pass rate', control: 1, candidate: 1, ok: true }, { name: 'mean score', control: 0.98, candidate: 0.91, ok: true }] } as unknown as Fix['proof']
    expect(slipped({ proof })).toEqual(['mean score'])
    expect(guardrailLine({ proof })).toBe('Guardrails: pass rate 1.00 → 1.00, mean score 0.98 → 0.91 (lower, within the one-case tolerance). Look at what failed before trusting it.')
    expect(guardrailLine({ proof: null })).toBeNull()
    expect(slipLine({ proof })).toBe('mean score 0.98 → 0.91, within one case')
    expect(slipLine({ proof: null })).toBeNull()
  })
  it('treats one value per side as a size', () => {
    const side = (mean: number, sd: number | null) => ({ mean, n: 8, sd, values: [] })
    expect(isSize({ control: side(622, 0), candidate: side(454, 0) })).toBe(true)
    expect(isSize({ control: side(622, 0), candidate: side(622, 0) })).toBe(false)
    expect(isSize({ control: side(622, 3), candidate: side(454, 0) })).toBe(false)
  })
  it('splits a reason after its first sentence, not inside parentheses', () => {
    expect(splitReason('X dropped from 1 to 2 (no spread. ok), and held. Criteria moved (a. b).')).toEqual(['X dropped from 1 to 2 (no spread. ok), and held.', 'Criteria moved (a. b).'])
    expect(splitReason('One sentence.')).toEqual(['One sentence.', ''])
  })
})

describe('nextStep', () => {
  const commit = [{ sha: 'a'.repeat(40), title: 'fix' }] as Fix['commits']
  it('says nothing while the fix runs', () => {
    expect(nextStep(fix())).toBeNull()
  })
  it('points an improved fix at its pull request, and never at a merge', () => {
    const s = nextStep(fix({ status: 'done', verdict: 'improved', commits: commit, pull_request: { number: 12, url: 'u', draft: true } as Fix['pull_request'] }))
    expect(s).toContain('#12')
    expect(s).toContain('never merges')
  })
  it('tells a no-change fix with code apart from one without', () => {
    expect(nextStep(fix({ status: 'done', verdict: 'no_change', commits: commit }))).toContain('open the PR anyway')
    expect(nextStep(fix({ status: 'done', verdict: 'no_change' }))).toContain('nothing to change')
  })
  it('sends an inconclusive proof to more frequent scenarios', () => {
    expect(nextStep(fix({ status: 'done', verdict: 'inconclusive', commits: commit }))).toContain('scenarios where the pattern happens more often')
  })
})

describe('verdictSentence', () => {
  const comparison = {
    name: 'tokens',
    unit: 'tokens/case',
    control: { mean: 1000, n: 5 },
    candidate: { mean: 700, n: 5 },
    delta_pct: -30,
    p_value: 0.02,
  }
  const proof = { comparison, guardrails: [{ name: 'pass rate', control: 1, candidate: 0.6, ok: false }] } as unknown as Fix['proof']

  it('is null without a verdict', () => {
    expect(verdictSentence(fix())).toBeNull()
  })
  it('prefers the backend reason', () => {
    expect(verdictSentence(fix({ verdict: 'improved', verdict_reason: 'Tokens fell 30%.' }))).toBe('Tokens fell 30%.')
  })
  it('builds a sentence from the numbers', () => {
    expect(verdictSentence(fix({ verdict: 'improved', proof }))).toBe(
      'Improved: tokens fell 30.0% (mean 1k to 700 tokens/case, p = 0.020), and no guardrail got worse.',
    )
    expect(verdictSentence(fix({ verdict: 'regression', proof }))).toBe('Regression: pass rate got worse.')
  })
  it('explains an empty fix and an incomplete proof', () => {
    expect(verdictSentence(fix({ verdict: 'no_change' }))).toBe('Claude Code made no change to the repository.')
    expect(verdictSentence(fix({ verdict: 'inconclusive' }))).toContain('Inconclusive')
  })
})

describe('actions', () => {
  it('offers PR anyway only for a finished, non-improved fix with commits and no PR', () => {
    const base = { status: 'done' as const, commits: [{ sha: 'a', title: 't' }] }
    expect(canOpenPrAnyway(fix({ ...base, verdict: 'no_change' }))).toBe(true)
    expect(canOpenPrAnyway(fix({ ...base, verdict: 'improved' }))).toBe(false)
    expect(canOpenPrAnyway(fix({ verdict: 'no_change', status: 'done' }))).toBe(false)
    expect(canOpenPrAnyway(fix({ ...base, verdict: 'regression', pull_request: { url: 'u', number: 1, draft: true } }))).toBe(false)
  })
  it('suggests the retry stage from the failure and never while active', () => {
    expect(retryOptions(fix({ status: 'coding' }))).toEqual([])
    const failed = fix({ status: 'failed', commits: [{ sha: 'a', title: 't' }], error: { stage: 'proving', message: 'x' } })
    expect(retryOptions(failed)).toEqual(['proving', 'coding'])
    expect(retryOptions(fix({ status: 'failed', error: { stage: 'coding', message: 'x' } }))).toEqual(['coding'])
  })
  it('builds the terminal command only when both parts exist', () => {
    expect(resumeCommand(fix())).toBeNull()
    expect(resumeCommand(fix({ worktree: '/data/worktrees/fx_1', claude: { ...fix().claude, session_id: 'abc-123' } }))).toBe(
      "cd /data/worktrees/fx_1 && claude --resume abc-123",
    )
    expect(resumeCommand(fix({ worktree: '/my data/wt', claude: { ...fix().claude, session_id: 's' } }))).toBe(
      "cd '/my data/wt' && claude --resume s",
    )
  })
})

describe('rankOpportunities', () => {
  const opp = (id: string, group: Opportunity['group'], status: Opportunity['status'] = 'open', caveat: string | null = null) =>
    ({ id, group, status, caveat }) as Opportunity
  const list = [opp('a', 'efficiency'), opp('b', 'reliability'), opp('c', 'quality', 'open', 'cold start'), opp('d', 'reliability', 'dismissed'), { ...opp('e', 'reliability'), fix_ids: ['fx_1'] }]
  it('keeps the backend order, folds caveats, dismissed ones and ones already tried', () => {
    const r = rankOpportunities(list, 'all')
    expect(r.main.map((o) => o.id)).toEqual(['a', 'b'])
    expect(r.tried.map((o) => o.id)).toEqual(['e'])
    expect(r.caveat.map((o) => o.id)).toEqual(['c'])
    expect(r.dismissed.map((o) => o.id)).toEqual(['d'])
  })
  it('filters by group', () => {
    expect(rankOpportunities(list, 'reliability').main.map((o) => o.id)).toEqual(['b'])
  })
  it('labels the total', () => {
    expect(totalLabel({ total: { value: 4.2e6, unit: 'tokens' } })).toBe('≈ 4.2M tokens over the window')
  })
})

describe('sideStatus', () => {
  it('speaks human', () => {
    expect(sideStatus({ status: 'in_progress', conclusion: null, failure: null })).toBe('running')
    expect(sideStatus({ status: 'completed', conclusion: 'success', failure: null })).toBe('finished')
    expect(sideStatus({ status: 'completed', conclusion: 'failure', failure: 'stack build failed' })).toBe('failed: stack build failed')
    expect(sideStatus({ status: 'completed', conclusion: 'failure', failure: null })).toBe('failed')
  })
})

describe('config patch', () => {
  const config: Config = {
    repo_path: '/home/ubuntu/workers',
    workers_repo: 'iii-hq/workers',
    e2e_repo: 'iii-hq/harness-e2e',
    e2e_workflow: 'exact-stack-e2e.yml',
    ingest: { enabled: true, every_minutes: 30, days: 7, max_runs: 60, suites: [], api_reserve: 2000, max_downloads: 400 },
    proof: { repetitions: 5, model: 'deepseek/deepseek-flash', stack: 'default', max_scenarios: 2, spec_runner_commit: '', spec_workflow_ref: '' },
    fix: { claude_bin: 'claude', model: null, max_minutes: 60, max_concurrent: 1, min_free_gb: 40 },
    pull_request: { enabled: true, draft: true },
  }
  it('is empty when nothing changed', () => {
    expect(configPatch(config, toForm(config))).toEqual({ patch: {}, errors: {} })
  })
  it('sends only the changed fields, nested', () => {
    const form = { ...toForm(config), 'ingest.days': '14', 'ingest.suites': 'pr, nightly', 'fix.model': 'opus', repo_path: '/srv/w' }
    expect(configPatch(config, form).patch).toEqual({
      repo_path: '/srv/w',
      ingest: { days: 14, suites: ['pr', 'nightly'] },
      fix: { model: 'opus' },
    })
  })
  it('clears a nullable field and reports bad numbers', () => {
    const withModel = { ...config, fix: { ...config.fix, model: 'opus' } }
    expect(configPatch(withModel, { ...toForm(withModel), 'fix.model': '' }).patch).toEqual({ fix: { model: null } })
    const bad = configPatch(config, { ...toForm(config), 'proof.repetitions': '0', 'ingest.days': 'abc' })
    expect(Object.keys(bad.errors)).toEqual(['ingest.days', 'proof.repetitions'])
  })
})

describe('polish helpers', () => {
  it('rounds impacts', () => {
    expect(impactLabel({ value: 1234.56, unit: 'tokens/case', note: '' })).toBe('≈ 1.2k tokens/case')
  })
  it('cuts long titles at a word and keeps a quoted excerpt closed', () => {
    expect(shortTitle('short title')).toBe('short title')
    const t = shortTitle('coder::edit fails with «old_string not found in src/reconcile.py while the text must match the file» in many cases', 60)
    expect(t.endsWith('…»')).toBe(true)
    expect(t).not.toMatch(/\s…/)
    expect(shortTitle('word '.repeat(40), 30)).toMatch(/word…$/)
  })
  it('says what Passed means', () => {
    expect(resultLabel({ passed: true, score: { awarded: 60, possible: 100 } })).toBe('Passed (60/100 points; the scenario sets the bar)')
    expect(resultLabel({ passed: false, score: { awarded: 2, possible: 5 } }, false)).toBe('Failed (2/5)')
  })
  it('labels the origin', () => {
    expect(originLabel('console')).toBe('Started from the console')
    expect(originLabel('api')).toBe('Started by an API call')
    expect(originLabel('ci-bot')).toBe('Started by ci-bot')
  })
  const ing = (over: Partial<IngestState>): IngestState => ({ state: 'idle', message: 'Up to date. Next read at 04:40 UTC.', running: false, last_started_at: null, last_finished_at: null, last_success_at: null, next_at: null, paused_until: null, last_error: null, last_new_runs: 0, quota: null, runs: 0, cases: 0, ...over })
  it('derives one reading state; a quota pause is calm and blocks reading', () => {
    expect(readingView(ing({}))).toMatchObject({ tone: 'ok', blocked: null })
    const paused = readingView(ing({ state: 'paused', message: 'Paused until 04:13 UTC: quota.' }))
    expect(paused).toMatchObject({ tone: 'ghost', text: 'Paused until 04:13 UTC: quota.', blocked: 'Paused until 04:13 UTC: quota.' })
    expect(readingView(ing({ state: 'reading', message: 'Reading…' })).blocked).not.toBeNull()
    expect(readingView(ing({ state: 'failed', last_error: 'gh exploded' }))).toMatchObject({ tone: 'alert', text: 'Last read failed: gh exploded', blocked: null })
  })
  it('words the quota only when known', () => {
    expect(quotaLine(null)).toBeNull()
    expect(quotaLine({ remaining: 1703, limit: 5000, reserve: 2000, reset_at: '2026-12-10T04:13:00Z' })).toBe(
      '1,703 of 5,000 GitHub API calls left this hour (resets 04:13 UTC); 2,000 kept for other tools.',
    )
  })
  it('multiplies the proof size live and is unknown for bad input', () => {
    expect(proofSize({ 'proof.max_scenarios': '2', 'proof.repetitions': '5' })).toEqual({ scenarios: 2, repetitions: 5, cases: 20 })
    expect(proofSize({ 'proof.max_scenarios': '', 'proof.repetitions': '5' })).toBeNull()
  })
})

describe('proof rigor', () => {
  it('shows means with a few significant decimals', () => {
    expect(fmtMean(0.65432)).toBe('0.654')
    expect(fmtMean(61243.7)).toBe('61,244')
    expect(fmtMean(31.256)).toBe('31.26')
    expect(fmtMean(null)).toBe('—')
  })
  const row = (rate: number | null, cp: number, dp: number, n = 10) => ({
    scenario: 's', baseline_rate: rate, baseline_cases: 20, control: { n, passed: cp, mean: 1 }, candidate: { n, passed: dp, mean: 1 },
  })
  it('flags weak scenarios and failures common to both sides', () => {
    expect(scenarioNotes(row(0.1, 10, 10)).weak).toMatch(/weak test/)
    expect(scenarioNotes(row(0.6, 10, 10))).toEqual({ weak: null, common: null })
    expect(scenarioNotes(row(null, 5, 4)).common).toBe("5 of 10 cases failed on both sides: the scenario's own criteria, unrelated to this change")
    expect(scenarioNotes(row(0.6, 10, 2)).common).toBeNull()
  })
  it('states the scope honestly', () => {
    expect(scopeSentence(2, 7, 5)).toBe('This proof ran 2 of the 7 scenarios where the pattern was seen (the most affected, cheapest), 5 repetitions each: n = 10 per side.')
    expect(scopeSentence(1, null, 3)).toBe('This proof ran 1 scenario, 3 repetitions each: n = 3 per side.')
  })
  it('never shows a dash for the rule', () => {
    expect(proofRule('—')).toMatch(/not recorded/)
    expect(proofRule('Improved when x.')).toBe('Improved when x.')
  })
  it('reads the attempt and builds links', () => {
    expect(proofAttempt('eval-fx_1-a2-control')).toBe(2)
    expect(proofAttempt('eval-fx_1-control')).toBeNull()
    expect(branchUrl('iii-hq/workers', 'eval/fx_1')).toBe('https://github.com/iii-hq/workers/tree/eval/fx_1')
    expect(compareUrl('iii-hq/workers', 'abc', 'eval/fx_1')).toBe('https://github.com/iii-hq/workers/compare/abc...eval/fx_1')
  })
})

describe('fix state on rows', () => {
  const fixes = { fx_a: { status: 'done' as const, verdict: 'no_change' as const }, fx_b: { status: 'coding' as const, verdict: null } }
  it('says running, tried with the outcome, or fixed', () => {
    expect(fixStateLine({ status: 'fixing', fix_ids: ['fx_a', 'fx_b'] }, fixes)).toEqual({ label: 'Fix running', fixId: 'fx_b', suffix: '' })
    expect(fixStateLine({ status: 'open', fix_ids: ['fx_a'] }, fixes)).toEqual({ label: 'Tried', fixId: 'fx_a', suffix: ' (no change)' })
    expect(fixStateLine({ status: 'fixed', fix_ids: ['fx_a'] }, fixes)?.label).toBe('Fixed')
    expect(fixStateLine({ status: 'open', fix_ids: [] }, fixes)).toBeNull()
  })
})

describe('proofOrigin', () => {
  it('uses the run link, else parses the request', () => {
    expect(proofOrigin({ source: 'ci', proof: null, request: null })).toBeNull()
    expect(proofOrigin({ source: 'proof', proof: { fix_id: 'fx_c3ecd2bc', side: 'control' }, request: 'eval-fx-c3ecd2bc-a2-control' })).toEqual({ fixId: 'fx_c3ecd2bc', side: 'control', attempt: 2 })
    expect(proofOrigin({ source: 'proof', proof: null, request: 'eval-fx-c3ecd2bc-a2-candidate' })).toEqual({ fixId: 'fx_c3ecd2bc', side: 'candidate', attempt: 2 })
  })
})

describe('attemptNumber', () => {
  const proof = { control: { request: 'eval-fx_1a2b3c4d-a4-control' } } as Fix['proof']
  it('uses the proof attempt so the Runs tab agrees', () => {
    expect(attemptNumber(proof, 2)).toBe(4)
  })
  it('falls back to the position without a proof', () => {
    expect(attemptNumber(null, 2)).toBe(2)
  })
})

describe('splitList', () => {
  it('splits a comma-separated field and drops blanks', () => {
    expect(splitList(' a, b ,, c ')).toEqual(['a', 'b', 'c'])
    expect(splitList('  ')).toEqual([])
  })
})

describe('scenarioWarnings', () => {
  const rates = [
    { scenario: 'dispatch_pipeline', rate: 0.47, cases: 15 },
    { scenario: 'state_machine_canvas_build', rate: 0.05, cases: 21 },
  ]
  it('warns about rare and unknown scenarios before a proof is spent', () => {
    expect(scenarioWarnings(['dispatch_pipeline'], rates)).toEqual([])
    const w = scenarioWarnings(['state_machine_canvas_build', 'nope'], rates)
    expect(w[0]).toContain("nope isn't among the opportunity's scenarios")
    expect(w[1]).toContain('state_machine_canvas_build (5% of 21)')
  })
  it('warns when a scenario is too noisy to show even the pattern gone', () => {
    const noisy = [{ scenario: 'canvas', rate: 0.5, cases: 21, detectable_drop: 1.4 }]
    expect(scenarioWarnings(['canvas'], noisy)[0]).toContain('even removing it entirely would not reliably show')
  })
  it('says nothing without rates', () => {
    expect(scenarioWarnings(['x'], [])).toEqual([])
    // naming more than a proof runs says which are left out
    expect(scenarioWarnings(['dispatch_pipeline', 'state_machine_canvas_build'], rates, 1)).toContain(
      'A proof runs 1 scenario (Settings › Proof › Scenarios per proof): state_machine_canvas_build would be left out. Raise the setting or name fewer.',
    )
  })
})

describe('firstParagraph', () => {
  it('keeps the first paragraph of a summary, plain and short', () => {
    expect(firstParagraph('I made **no change**. The cause is `deepseek`.\n\n**Details**\n- a')).toBe('I made no change. The cause is deepseek.')
    expect(firstParagraph('word '.repeat(200)).length).toBeLessThanOrEqual(400)
  })
})

describe('fmtMean of an empty sum', () => {
  it('reads -0 as 0', () => {
    expect(fmtMean(-0)).toBe('0')
  })
})

describe('combinedPower', () => {
  const r = (scenario: string, rate: number, mean: number, sd: number) => ({ scenario, rate, cases: 20, ci_mean: mean, ci_sd: sd, repetitions: 5 })
  const rates = [r('canvas', 1, 300, 200), r('form', 0.95, 300, 200), r('rare', 0.05, 300, 200)]
  it('combines the named scenarios and says the repetitions needed', () => {
    // sd 200, 10 per side: 2.487·200·√0.2 ≈ 222.4 → 74% of 300; full removal 2·(2.487·200/300)² ≈ 5.5 → 6 per side
    const p = combinedPower(['canvas', 'form'], rates)!
    expect(p.perSide).toBe(10)
    expect(Math.round(p.drop * 100)).toBe(74)
    expect(p.fullPerSide).toBe(6)
    expect(p.halfPerSide).toBe(22)
    expect(p.repsNeeded).toBe(3)
  })
  it('defaults to where the pattern is most frequent', () => {
    expect(defaultProofScenarios(rates)).toEqual(['canvas', 'form'])
    expect(combinedPower([], rates)).toBeNull()
  })
})

describe('smokeNote', () => {
  it('says what guardrails that never failed rule out', () => {
    expect(smokeNote([{ name: 'pass rate', candidate: 1, ok: true }], 10)).toContain('about 30% of cases')
    expect(smokeNote([{ name: 'pass rate', candidate: 0.8, ok: true }], 10)).toBeNull()
    expect(smokeNote([], 10)).toBeNull()
  })
})

describe('targeted scenarios', () => {
  const rate = (scenario: string, r: number, mean: number, sd: number) => ({ scenario, rate: r, cases: 20, ci_mean: mean, ci_sd: sd, repetitions: 5, detectable_drop: null })
  it('offers one when CI cannot show the effect', () => {
    // rare in every scenario
    expect(wantsTargeted([rate('a', 0.05, 0.1, 0.4), rate('b', 0.02, 0.05, 0.2)])).toBe(true)
    // frequent and steady: a proof on CI scenarios can show it
    expect(wantsTargeted([rate('a', 0.9, 10, 1)])).toBe(false)
    // frequent but spread so wide that halving does not show
    expect(wantsTargeted([rate('a', 0.5, 1, 3)])).toBe(true)
  })
  it('says what the probe saw', () => {
    expect(probeLine({ values: [3, 0, 2], mean: 1.67, sd: 1.53, repetitions_needed: 13 })).toBe(
      'On the control: the pattern in 2 of 3 cases, mean 1.67, sd 1.53; 10 repetitions per side show it halved.',
    )
    expect(probeLine({ values: [] })).toBeNull()
  })
})

describe('humanTitle', () => {
  it('names the failing calls by their error', () => {
    expect(humanTitle('`shell` calls fail with «remote error (invocation_failed): serialization error» in 40 of 513 cases of 7 scenarios')).toBe('Shell: serialization error')
    expect(humanTitle('`coder` calls fail with «did not run: its arguments are not valid JSON» in 77 of 539 cases of 8 scenarios')).toBe('Coder: arguments not valid JSON')
    expect(humanTitle('`workflow` calls fail with «did not run: its arguments stopped before the JSON object was complete» in 6 of 206 cases of 2 scenarios')).toBe('Workflow: arguments cut off')
    expect(humanTitle('`coder` calls fail with «node_modules/iii-sdk/dist/index.d.ts: not found or not accessible. Verify the pa» in 22 of 309 cases of 3 scenarios')).toBe('Coder: index.d.ts not found')
    expect(humanTitle('`shell` calls fail with «invocation timed out» in 30 of 232 cases of 3 scenarios')).toBe('Shell: invocation timed out')
    expect(humanTitle('E2E fixture functions fail with «boom» in 2 of 9 cases')).toBe('E2E fixture: boom')
  })
  it('names notices, prefixes and the rest without the counts', () => {
    expect(humanTitle('The `hook:mention_providers` notice is added to the context in 5252 of 5253 cases of 77 scenarios')).toBe('Mention-providers notice')
    expect(humanTitle('The `registry-changed` notice is added to the context in 59 of 76 cases of 6 scenarios')).toBe('Registry-changed notice')
    expect(humanTitle('The cached prefix (system prompt or tools) changes mid-session in 140 of 208 cases of 7 scenarios')).toBe('Cached prefix changes mid-session')
    expect(humanTitle('Criterion `writes_file` fails in 4 of 9 cases (44%)')).toBe('Criterion writes_file fails')
    expect(humanTitle('Cut repeated calls')).toBe('Cut repeated calls')
  })
})

describe('the verdict as a number', () => {
  const side = (values: number[]) => ({ mean: values.reduce((a, b) => a + b, 0) / values.length, n: values.length, sd: values.every((v) => v === values[0]) ? 0 : 1, values })
  const comparison = { name: 'notice_chars_by_kind[hook:mention_providers]', unit: 'chars/case', control: side([622, 622, 622]), candidate: side([454, 454, 454]), delta_pct: -27.0096, p_value: 0.0002, test: 'Mann-Whitney U, two-sided' }
  const proof = { comparison } as unknown as Fix['proof']
  it('leads with the change, in words', () => {
    expect(metricLabel('notice_chars_by_kind[hook:memory]')).toBe('notice size')
    expect(metricLabel('steps')).toBe('steps')
    expect(signedPct(-27.0096)).toBe('−27%')
    expect(signedPct(-3.875)).toBe('−3.9%')
    expect(verdictNumber({ proof })).toBe('−27% notice size · 622 → 454 chars per case')
    expect(verdictNumber({ proof: null })).toBeNull()
  })
  it('says why there is no test for a size, and gives p otherwise', () => {
    expect(verdictNote({ proof })).toBe('The same value in every case of each side, so no test is needed.')
    const spread = { comparison: { ...comparison, control: side([1, 2, 3]), candidate: side([1, 2, 2]), p_value: 0.46 } } as unknown as Fix['proof']
    expect(verdictNote({ proof: spread })).toBe('p 0.460, Mann-Whitney U, two-sided.')
  })
})

describe('needsYou', () => {
  const now = Date.parse('2026-12-11T12:00:00Z')
  const pr = (state?: 'open' | 'closed' | 'merged') => ({ url: 'u', number: 1, draft: true, ...(state ? { state } : {}) })
  const fixes = [
    fix({ id: 'a', status: 'done', verdict: 'improved', pull_request: pr('open') }),
    fix({ id: 'b', status: 'done', verdict: 'inconclusive', pull_request: pr('closed') }),
    fix({ id: 'c', status: 'done', verdict: 'no_change', pull_request: pr() }),
    fix({ id: 'd', status: 'failed', updated_at: '2026-12-11T10:00:00Z' }),
    fix({ id: 'e', status: 'cancelled', updated_at: '2026-11-01T10:00:00Z' }),
    fix({ id: 'f', status: 'failed', opportunity_id: 'op', created_at: '2026-12-10T00:00:00Z', updated_at: '2026-12-11T09:00:00Z' }),
    fix({ id: 'g', status: 'coding', opportunity_id: 'op', created_at: '2026-12-11T00:00:00Z' }),
  ]
  const opps = [
    { id: 'o1', status: 'open', caveat: null, fix_ids: [] },
    { id: 'o2', status: 'open', caveat: null, fix_ids: ['x'] },
    { id: 'o3', status: 'open', caveat: 'by design', fix_ids: [] },
    { id: 'o4', status: 'dismissed', caveat: null, fix_ids: [] },
    { id: 'o5', status: 'open', caveat: null, fix_ids: [] },
  ] as unknown as Opportunity[]
  it('lists open PRs, recent failures not retried, what runs and what is worth fixing', () => {
    const n = needsYou(fixes, opps, now)
    expect(n.review.map((f) => f.id)).toEqual(['a', 'c'])
    expect(n.failed.map((f) => f.id)).toEqual(['d'])
    expect(n.running.map((f) => f.id)).toEqual(['g'])
    expect(n.worth.map((o) => o.id)).toEqual(['o1', 'o5'])
  })
  it('counts the week by verdict', () => {
    expect(weekCounts(fixes, now)).toMatchObject({ fixes: 7, improved: 1, no_change: 1, inconclusive: 1 })
  })
  it('shows the step that runs', () => {
    expect(progress(fixes[6])).toMatchObject({ step: 'Claude Code', total: 5 })
  })
})

describe('dot charts', () => {
  it('stacks marks that would touch', () => {
    expect(swarm([10, 10, 10, 40], 10)).toEqual([0, 1, -1, 0])
    expect(swarm([0, 5, 30], 10)).toEqual([0, 1, 0])
  })
  it('rounds the axis around the values', () => {
    expect(axis([454, 622])).toEqual({ lo: 450, hi: 650, ticks: [450, 500, 550, 600, 650] })
    expect(axis([69836, 112479]).ticks).toEqual([60000, 80000, 100000, 120000])
    expect(axis([1909]).ticks[0]).toBeLessThan(1909)
  })
})
