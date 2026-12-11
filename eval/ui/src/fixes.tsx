import {
  Button,
  Chip,
  Dialog,
  Input,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  List,
  ListItem,
  Markdown,
  Select,
  ShadcnTextarea,
  Skeleton,
  StatusPanel,
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
  TerminalCommandLine,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { Check, Circle, ExternalLink, GitPullRequest, Loader, Minus, TriangleAlert, Wrench, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { EvalApi } from './api'
import {
  ago,
  splitList,
  scenarioWarnings,
  combinedPower,
  defaultProofScenarios,
  canOpenPrAnyway,
  fmtDateTime,
  fmtNum,
  fmtP,
  fmtPct,
  fmtUsd,
  branchUrl,
  compareUrl,
  fmtMean,
  GUARDRAIL_NAMES,
  pct0,
  proofRule,
  scenarioNotes,
  scopeSentence,
  VERDICT_LABEL,
  sideStatus,
  originLabel,
  originShort,
  isActive,
  isSize,
  nextStep,
  slipped,
  guardrailLine,
  splitReason,
  RETRY_LABEL,
  type RetryFrom,
  retryOptions,
  resumeCommand,
  shortSha,
  type StepState,
  stageTimeline,
  verdictSentence,
  smokeNote,
  humanTitle,
  metricLabel,
  signedPct,
  verdictNumber,
  verdictNote,
} from './model'
import { ChartLegend, DotChart } from './charts'
import { ErrorPanel, ExtLink, Facts, FixChip, Section, Split, useAct, useLoad, VerdictChip } from './shared'
import type { Attempt, Fix, MetricComparison, ProofSide, ScenarioProof, ScenarioRate, Verdict } from './types'

export function FixesTab({
  api,
  narrow,
  selected,
  setSelected,
  openOpportunity,
}: {
  api: EvalApi
  narrow: boolean
  openOpportunity: (id: string) => void
  selected: string | null
  setSelected: (id: string | null) => void
}) {
  const list = useLoad(api.fixes, [], (d) => (d?.fixes.some(isActive) ? 5000 : false))
  const [creating, setCreating] = useState(false)
  const fixes = list.data?.fixes ?? []

  const listBody = (
    <>
      <div className="eval-ui-toolbar">
        <span className="eval-ui-hint">{fixes.length ? `${fixes.length} fix${fixes.length === 1 ? '' : 'es'}` : ' '}</span>
        <Button variant="primary" size="sm" onClick={() => setCreating(true)}>New fix</Button>
      </div>
      {list.loading ? (
        <div className="eval-ui-skeletons" aria-busy="true">
          {[0, 1, 2].map((i) => <Skeleton key={i} className="eval-ui-skel-row" />)}
        </div>
      ) : list.error && !list.data ? (
        <ErrorPanel headline="Could not load fixes" message={list.error} onRetry={list.reload} />
      ) : fixes.length === 0 ? (
        <EmptyState
          icon={Wrench}
          title="No fixes yet"
          description="A fix is Claude Code changing the Harness in its own worktree, then proven with two E2E runs. Start one from an opportunity, or describe your own objective."
          action={{ label: 'New fix', onClick: () => setCreating(true) }}
        />
      ) : (
        <List aria-label="Fixes">
          {fixes.map((f) => (
            <ListItem
              key={f.id}
              selected={f.id === selected}
              label={humanTitle(f.objective)}
              description={
                <span className="eval-ui-row-meta">
                  <span>{rowSummary(f)}</span>
                  <span><code>{f.id}</code> · {ago(formatRelative(f.created_at))} · {originShort(f.origin)}</span>
                </span>
              }
              trailing={f.verdict && f.status === 'done' ? <VerdictChip verdict={f.verdict} /> : <FixChip status={f.status} />}
              onClick={() => setSelected(f.id)}
            />
          ))}
        </List>
      )}
    </>
  )

  return (
    <div className="eval-ui-tab">
      <div className="eval-ui-tab__body">
        {fixes.length === 0 ? (
          <div className="eval-ui-scroll">{listBody}</div>
        ) : (
        <Split
          narrow={narrow}
          list={listBody}
          detail={selected ? <FixDetail key={selected} api={api} id={selected} listed={fixes.find((f) => f.id === selected) ?? null} onChanged={list.reload} openOpportunity={openOpportunity} /> : null}
          placeholder={
            <EmptyState
              compact
              title="Pick a fix"
              description="You will see its stages, the Claude Code log, the proof table and the pull request."
            />
          }
          detailKey={selected}
          onBack={() => setSelected(null)}
          backLabel="Fixes"
        />
        )}
      </div>
      <NewFixDialog
        api={api}
        open={creating}
        onClose={() => setCreating(false)}
        onCreated={(id) => {
          setCreating(false)
          list.reload()
          setSelected(id)
        }}
      />
    </div>
  )
}

function NewFixDialog({ api, open, onClose, onCreated }: { api: EvalApi; open: boolean; onClose: () => void; onCreated: (id: string) => void }) {
  const [objective, setObjective] = useState('')
  const [notes, setNotes] = useState('')
  const a = useAct()
  const submit = async () => {
    const res = await a.act('start', () =>
      api.startFix({ objective: objective.trim(), ...(notes.trim() ? { notes: notes.trim() } : {}) }),
    )
    if (res) {
      setObjective('')
      setNotes('')
      onCreated(res.fix.id)
    }
  }
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogTitle>New fix</DialogTitle>
        <DialogDescription>
          Describe what Claude Code should improve in the Harness. It works in a separate worktree, and nothing is merged.
        </DialogDescription>
        <div className="eval-ui-form">
          <label className="eval-ui-label" htmlFor="eval-objective">Objective</label>
          <ShadcnTextarea
            id="eval-objective"
            rows={3}
            autoFocus
            value={objective}
            placeholder="e.g. Stop the agent from re-reading function contracts it already has"
            onChange={(e) => setObjective(e.target.value)}
          />
          <label className="eval-ui-label" htmlFor="eval-notes">Notes (optional)</label>
          <ShadcnTextarea id="eval-notes" rows={2} value={notes} onChange={(e) => setNotes(e.target.value)} />
          {a.error ? <ErrorPanel headline="Could not start the fix" message={a.error} /> : null}
          <div className="eval-ui-actions">
            <Button variant="ghost" onClick={onClose}>Cancel</Button>
            <Button variant="primary" onClick={submit} disabled={!objective.trim() || a.busy !== null}>
              {a.busy ? 'Starting…' : 'Start fix'}
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}

function FixDetail({ api, id, listed, onChanged, openOpportunity }: { api: EvalApi; id: string; listed: Fix | null; onChanged: () => void; openOpportunity: (id: string) => void }) {
  const got = useLoad(() => api.fix(id), [id], (d) => (d && !isActive(d.fix) ? false : d ? 3000 : 6000))
  const fix = got.data?.fix ?? listed
  const a = useAct()
  const { confirm, dialog } = useConfirm()
  const [from, setFrom] = useState<RetryFrom | null>(null)
  const [retryNotes, setRetryNotes] = useState('')
  const [retryScenarios, setRetryScenarios] = useState('')
  const [showRetry, setShowRetry] = useState(false)
  const cfg = useLoad(api.config, [])
  const opps = useLoad(api.opportunities, [])
  const repo = cfg.data?.config.workers_repo ?? null
  const currentOpp = opps.data?.opportunities.find((o) => (o.fix_ids ?? []).includes(id)) ?? opps.data?.opportunities.find((o) => o.id === listed?.opportunity_id) ?? null

  // Keep the list's row in step with what the detail learns.
  const stamp = got.data?.fix.updated_at
  useEffect(() => {
    if (stamp) onChanged()
  }, [stamp])

  if (!fix) {
    return got.error ? (
      <ErrorPanel headline="Could not load this fix" message={got.error} onRetry={got.reload} />
    ) : (
      <div className="eval-ui-skeletons" aria-busy="true"><Skeleton className="eval-ui-skel-row" /><Skeleton className="eval-ui-skel-row" /></div>
    )
  }

  const run = async (name: string, fn: () => Promise<unknown>) => {
    const ok = await a.act(name, fn)
    if (ok) {
      got.reload()
      onChanged()
    }
  }
  // an improved fix with its PR is done: retrying stays one click away, not in the way
  const quiet = fix.verdict === 'improved' && !!fix.pull_request && !showRetry
  const options = quiet ? [] : retryOptions(fix)
  const retryFrom = from && options.includes(from) ? from : options[0]
  const command = resumeCommand(fix)

  const cancel = async () => {
    if (await confirm({ title: 'Cancel this fix?', description: 'Claude Code and any running proof are stopped. You can retry later.', tone: 'danger', confirmLabel: 'Cancel fix' })) {
      await run('cancel', () => api.cancelFix(fix.id))
    }
  }
  const openPr = async () => {
    if (await confirm({ title: 'Open the pull request anyway?', description: `${fix.verdict ? VERDICT_LABEL[fix.verdict] : 'No verdict'}: ${verdictSentence(fix) ?? 'the proof has no verdict.'} Open a pull request anyway? It is opened as configured (draft or ready) and carries the proof table, including this verdict.`, confirmLabel: 'Open pull request anyway' })) {
      await run('pr', () => api.openPr(fix.id))
    }
  }

  return (
    <article className="eval-ui-detail">
      <div className="eval-ui-chips">
        <FixChip status={fix.status} />
        {fix.verdict ? <VerdictChip verdict={fix.verdict} /> : null}
        {fix.attempt > 1 ? <Chip tone="neutral">Attempt {fix.attempt}</Chip> : null}
        {fix.pull_request ? (
          <ExtLink href={fix.pull_request.url}>PR #{fix.pull_request.number}{prState(fix.pull_request)}</ExtLink>
        ) : null}
      </div>
      <h2 className="eval-ui-title">{humanTitle(fix.objective)}</h2>
      {humanTitle(fix.objective) !== fix.objective ? <p className="eval-ui-hint eval-ui-wrap">{fix.objective}</p> : null}
      {fix.verdict ? null : <p className="eval-ui-prose">{fix.stage_detail}</p>}
      {fix.verdict ? <VerdictPanel fix={fix} /> : null}
      <Facts
        rows={[
          ...(currentOpp ? [['Opportunity now', <Button variant="ghost" size="sm" className="eval-ui-textlink" onClick={() => openOpportunity(currentOpp.id)}>{currentOpp.metric.cases_affected} of {currentOpp.metric.cases_total} cases affected</Button>] as [string, React.ReactNode]] : []),
          ...(fix.notes ? [['Your note', <LongText text={fix.notes} />] as [string, React.ReactNode]] : []),
          ...(fix.targeted?.spec && fix.targeted.status === 'ready' ? [['Targeted scenario', <span className="eval-ui-wrap">
            <code>{fix.targeted.spec.id}</code> ({(fix.targeted.sha256 ?? '').slice(0, 19)}…), frozen when the fix started: Claude Code reads it as a reproduction and the proof reads the metric on it as <code>spec_1</code>.
          </span>] as [string, React.ReactNode]] : []),
          ['Cost', <>{fmtUsd(fix.claude.cost_usd)} Claude Code (your plan, not billed per token) · {fix.proof ? (fix.proof.cost_usd === null && fix.verdict === null ? 'proof cost known once the runs are read' : `${fmtUsd(fix.proof.cost_usd)} proof (model cost of both E2E sides)`) : !isActive(fix) && fix.commits.length === 0 ? 'no proof, Claude Code made no change' : 'no proof yet'}</>],
        ]}
      />
      {got.error && got.data ? <ErrorPanel headline="Could not refresh this fix" message={got.error} onRetry={got.reload} /> : null}
      {fix.error ? (
        <StatusPanel variant="alert" role="alert" headline={`Failed at ${fix.error.stage}`} detail={<span className="eval-ui-wrap">{fix.error.message}</span>} />
      ) : null}
      {a.error ? <ErrorPanel headline="That did not work" message={a.error} /> : null}

      <div className="eval-ui-actions">
        {isActive(fix) ? <Button variant="secondary" onClick={cancel} disabled={a.busy !== null}>Cancel</Button> : null}
        {options.length ? (
          <span className="eval-ui-retry">
            <Select<RetryFrom>
              aria-label="Retry from"
              value={retryFrom}
              options={options.map((o) => ({ value: o, label: `From ${RETRY_LABEL[o]}` }))}
              onChange={setFrom}
            />
            <Button variant="secondary" onClick={() => run('retry', () => api.retryFix(fix.id, retryFrom, retryFrom === 'coding' ? retryNotes.trim() || undefined : undefined, retryFrom !== 'pull_request' && retryScenarios.trim() ? splitList(retryScenarios) : undefined))} disabled={a.busy !== null}>
              Retry
            </Button>
          </span>
        ) : null}
        {quiet && retryOptions(fix).length ? <Button variant="ghost" onClick={() => setShowRetry(true)}>Retry or change this fix</Button> : null}
        {canOpenPrAnyway(fix) ? (
          <Button variant="ghost" onClick={openPr} disabled={a.busy !== null} title="The proof did not show an improvement: a PR would rest on review alone.">Open PR anyway</Button>
        ) : null}
      </div>
      {options.length ? (
        <details className="eval-ui-details" open={fix.verdict === 'inconclusive' ? true : undefined}>
          <summary>Notes and scenarios for the retry</summary>
      {options.length && retryFrom === 'coding' ? (
        <div className="eval-ui-form eval-ui-retry-notes">
          <label className="eval-ui-label" htmlFor={`retry-${fix.id}`}>Notes for the retry (optional)</label>
          <ShadcnTextarea
            id={`retry-${fix.id}`}
            rows={2}
            value={retryNotes}
            placeholder="Tell Claude Code what to do differently"
            onChange={(e) => setRetryNotes(e.target.value)}
          />
          <p className="eval-ui-hint">The previous attempt, its commits and the proof result are passed along.</p>
        </div>
      ) : null}
      {options.length && retryFrom !== 'pull_request' ? (
        <ScenarioField
          id={`retry-sc-${fix.id}`}
          value={retryScenarios}
          onChange={setRetryScenarios}
          rates={fix.scenario_rates ?? []}
          max={cfg.data?.config.proof.max_scenarios}
          placeholder={fix.requested_scenarios.join(', ')}
          empty={fix.requested_scenarios.length ? `the ones ${fix.requested_by ?? 'someone'} named` : retryFrom === 'coding' ? 'the choice to Claude Code, or else where the pattern is most frequent' : "eval's choice: where the pattern is most frequent"}
        />
      ) : null}
        </details>
      ) : null}
      {dialog}

      {!fix.verdict ? (
      <Section title="Progress">
        <Timeline fix={fix} />
      </Section>
      ) : null}

      {fix.attempt > 1 ? (
        <Section title="Earlier attempts" hint={historyHint(fix)}>
          {fix.attempts.map((at, i) => <AttemptEntry key={i} at={at} />).reverse()}
        </Section>
      ) : null}

      <Section title="What changed">
        <Facts
          rows={[
            ['Change', fix.diff_note ? <>{fix.diff_stat ?? 'unknown'}<br /><span className="eval-ui-hint">{fix.diff_note}</span></> : fix.diff_stat ?? (fix.commits.length ? 'unknown' : '—')],
          ]}
        />
        {fix.claude.summary ? <div className="eval-ui-prose eval-ui-md eval-ui-summary-text"><Markdown>{fix.claude.summary}</Markdown></div> : null}
        <h4 className="eval-ui-subtitle">Commits</h4>
        {fix.commits.length ? (
          <ul className="eval-ui-commits">
            {fix.commits.map((c) => (
              <li key={c.sha}><code>{shortSha(c.sha)}</code> <span>{c.title}</span></li>
            ))}
          </ul>
        ) : (
          <p className="eval-ui-hint">{isActive(fix) ? 'No commits yet.' : 'Claude Code made no commits.'}</p>
        )}
        {fix.changed_paths.length ? (
          <details className="eval-ui-details">
            <summary>{fix.changed_paths.length} changed file{fix.changed_paths.length === 1 ? '' : 's'}</summary>
            <ul className="eval-ui-paths">{fix.changed_paths.map((p) => <li key={p}><code>{p}</code></li>)}</ul>
          </details>
        ) : null}
      </Section>

      <Section id={`eval-proof-${fix.id}`} title="Proof" hint="The same E2E runs twice: control with the harness built from the base commit, candidate with the harness built from the fix. Lower is better for every metric below.">
        {fix.proof ? <Proof fix={fix} oppScenarios={fix.opportunity_id ? opps.data?.opportunities.find((o) => o.id === fix.opportunity_id)?.scenarios.length ?? null : null} /> : <p className="eval-ui-hint">{isActive(fix) ? 'The proof starts once Claude Code has pushed a commit.' : 'No proof was run for this fix.'}</p>}
      </Section>

      {fix.verdict ? (
      <Section title="Progress">
        <Timeline fix={fix} />
      </Section>
      ) : null}

      <Section title="Claude Code session">
        <Facts
          rows={[
            ['Turns', fmtNum(fix.claude.num_turns, 0)],
            ['Branch', fix.branch ? (repo ? <ExtLink href={branchUrl(repo, fix.branch)}><code>{fix.branch}</code></ExtLink> : <code>{fix.branch}</code>) : '—'],
            ['Base', fix.base_sha ? <>origin/main at <code>{shortSha(fix.base_sha)}</code> when the fix started{repo && fix.branch ? <> · <ExtLink href={compareUrl(repo, fix.base_sha, fix.branch)}>Compare on GitHub</ExtLink></> : null}</> : '—'],
          ]}
        />
        <Briefing text={fix.briefing} />
        <h4 className="eval-ui-subtitle">Recent activity</h4>
        {fix.claude.log.length ? (
          <pre className="eval-ui-log" tabIndex={0} aria-label="Claude Code log, last events">{fix.claude.log.join('\n')}</pre>
        ) : (
          <p className="eval-ui-hint">The log appears once Claude Code starts working.</p>
        )}
      </Section>

      {fix.pr_preview ? (
        <Section title="Pull request preview" hint="What the pull request would contain right now.">
          <details className="eval-ui-details">
            <summary>{fix.pr_preview.title}</summary>
            <div className="eval-ui-prose eval-ui-md"><Markdown>{fix.pr_preview.body}</Markdown></div>
          </details>
        </Section>
      ) : null}

      <Section title="Pull request">
        {fix.pull_request ? (
          <p className="eval-ui-prose eval-ui-inline">
            <GitPullRequest size={16} aria-hidden /> <ExtLink href={fix.pull_request.url}>Pull request #{fix.pull_request.number}</ExtLink>
            {fix.pull_request.draft ? ' (draft)' : ''}
          </p>
        ) : (
          <p className="eval-ui-hint">
            {fix.status === 'done'
              ? 'No pull request was opened.'
              : 'A pull request is opened after the proof if the verdict is improved. Otherwise you can open it yourself.'}
          </p>
        )}
      </Section>

      <Section title="Continue in a terminal" hint="Opens the same Claude Code session in the fix's worktree. Run this on the machine that runs eval (ssh there first).">
        {command ? (
          <TerminalCommandLine command={command} copy />
        ) : (
          <p className="eval-ui-hint">Available once the worktree exists and Claude Code has started a session.</p>
        )}
      </Section>
      <p className="eval-ui-hint">{originLabel(fix.origin)} · created {fmtDateTime(fix.created_at)} · updated {ago(formatRelative(fix.updated_at))} · <code>{fix.id}</code></p>
    </article>
  )
}

const STEP_ICON: Record<StepState, typeof Check> = {
  done: Check,
  active: Loader,
  failed: X,
  cancelled: X,
  pending: Circle,
  skipped: Minus,
}
const STEP_WORD: Record<StepState, string> = {
  done: 'Done',
  active: 'In progress',
  failed: 'Failed',
  cancelled: 'Cancelled',
  pending: 'Waiting',
  skipped: 'Skipped',
}

function Timeline({ fix }: { fix: Fix }) {
  return (
    <ol className="eval-ui-steps">
      {stageTimeline(fix).map((s) => {
        const Icon = STEP_ICON[s.state]
        return (
          <li key={s.key} className="eval-ui-step" data-state={s.state} aria-current={s.state === 'active' ? 'step' : undefined}>
            <span className="eval-ui-step__icon"><Icon size={16} aria-hidden className={s.state === 'active' ? uiClasses.spin : undefined} /></span>
            <span className="eval-ui-step__body">
              <span className="eval-ui-step__label">{s.label} <span className="eval-ui-hint">{STEP_WORD[s.state]}</span></span>
              <span className="eval-ui-step__detail eval-ui-wrap">{s.detail}</span>
            </span>
          </li>
        )
      })}
    </ol>
  )
}

/** Newest first, and an honest count when older attempts were never recorded. */
function historyHint(fix: Fix): string {
  const earlier = fix.attempt - 1
  const missing = earlier - fix.attempts.length
  const base = 'Each retry moves its result here. Newest first.'
  if (missing <= 0) return base
  if (missing === earlier) return `${base} ${earlier === 1 ? 'The earlier attempt ran' : `The ${earlier} earlier attempts ran`} before eval kept a history, so ${earlier === 1 ? 'it is' : 'they are'} not here.`
  return `${base} ${missing} of the ${earlier} earlier attempts ${missing === 1 ? 'is' : 'are'} not here: ${missing === 1 ? 'it' : 'they'} ran before eval kept a history.`
}

/** Scenarios for the next proof, with how often the pattern shows in each in
 *  CI, and a warning before a proof is spent where it can't show anything. */
export function ScenarioField({ id, value, onChange, rates, placeholder, empty, max }: { id: string; value: string; onChange: (v: string) => void; rates: ScenarioRate[]; placeholder: string; empty: string; max?: number }) {
  const named = splitList(value)
  const warn = scenarioWarnings(named, rates, max)
  const power = combinedPower(named.length ? named.slice(0, max ?? named.length) : defaultProofScenarios(rates, max), rates)
  return (
    <div className="eval-ui-form eval-ui-retry-notes">
      <label className="eval-ui-label" htmlFor={id}>Scenarios for the proof (optional)</label>
      <Input id={id} value={value} preserveCase placeholder={placeholder || rates.slice(0, 2).map((r) => r.scenario).join(', ')} onChange={onChange} />
      <p className="eval-ui-hint">Comma-separated. Empty leaves {empty}. The drops are what a proof at the configured repetitions would reliably show, from the metric&rsquo;s spread in CI.</p>
      {rates.length ? (
        <p className="eval-ui-hint">
          Pattern in CI:{' '}
          {[...rates].sort((a, b) => (b.rate ?? 0) - (a.rate ?? 0)).map((r, i) => (
            <span key={r.scenario}>{i ? ' · ' : ''}<code>{r.scenario}</code> {pct0(r.rate)} of {r.cases}{r.detectable_drop != null ? (r.detectable_drop >= 1 ? ', alone shows no drop short of removal' : r.detectable_drop < 0.005 ? ', alone shows any drop (the same in every CI case)' : `, alone shows drops of ${Math.round(r.detectable_drop * 100)}%+`) : ''}</span>
          ))}
        </p>
      ) : null}
      {power ? (
        <p className={`eval-ui-hint${power.repsNeeded > power.repetitions ? ' eval-ui-flag' : ''}`} role="status">
          {named.length ? 'A proof of ' : 'A proof of the scenarios where the pattern is most frequent, '}
          {power.scenarios.map((s, i) => <span key={s}>{i ? ', ' : ''}<code>{s}</code></span>)} at {power.repetitions} repetitions ({power.perSide} cases per side) reliably shows {power.drop < 0.005 ? 'any drop: the metric is the same in every CI case of these scenarios, so even a small, steady cut shows' : <>a drop of {power.drop >= 1 ? 'no size short of removing the pattern' : `${Math.round(power.drop * 100)}% of the CI mean or more`}</>}.{' '}
          {power.drop < 0.005 ? null : <>Showing it halved takes about {power.halfPerSide} cases per side, and gone entirely about {power.fullPerSide}.{' '}</>}
          {power.repsNeeded > power.repetitions ? (
            <>Raise proof.repetitions in Settings from {power.repetitions} to {power.repsNeeded} (about {Math.ceil(power.repsNeeded / power.repetitions)}× the E2E cost), or eval won&rsquo;t dispatch the proof.</>
          ) : power.halfPerSide > power.perSide ? (
            <>At {power.repetitions} repetitions it can show the pattern gone, not halved; halving needs proof.repetitions {Math.ceil(power.halfPerSide / power.scenarios.length)}.</>
          ) : (
            <>At {power.repetitions} repetitions it can show the pattern halved or gone.</>
          )}
        </p>
      ) : null}
      {warn.map((w) => <p key={w} className="eval-ui-hint eval-ui-flag" role="status">{w}</p>)}
    </div>
  )
}

function AttemptEntry({ at }: { at: Attempt }) {
  const reason = at.error?.message ?? at.verdict_reason
  const p = at.proof
  return (
    <details className="eval-ui-details eval-ui-attempt">
      <summary>
        <span className="eval-ui-inline">
          <strong>{at.number ? `Attempt ${at.number}` : 'Earlier attempt (not numbered)'}</strong>
          {at.error ? <Chip tone={at.error.stage === 'cancelled' ? 'neutral' : 'danger'}>{at.error.stage === 'cancelled' ? 'cancelled' : `failed at ${at.error.stage}`}</Chip> : at.verdict ? <VerdictChip verdict={at.verdict} /> : null}
          <span className="eval-ui-hint">{at.ended_at ? fmtDateTime(at.ended_at) : ''}</span>
        </span>
        {reason ? <span className="eval-ui-prose eval-ui-wrap eval-ui-attempt__reason">{reason}</span> : null}
      </summary>
      {at.notes ? <Facts rows={[['Your note', <LongText text={at.notes} />]]} /> : null}
      {at.comparison ? <ComparisonTable rows={[at.comparison]} /> : null}
      {at.by_scenario.length ? <ScenarioTable rows={at.by_scenario} /> : null}
      {p ? (
        <Facts
          rows={[
            ['Scenarios', <span className="eval-ui-mono-list">{p.scenarios.map((s) => <code key={s}>{s}</code>)}</span>],
            ['Size', `${p.scenarios.length} scenario${p.scenarios.length === 1 ? '' : 's'} × ${p.repetitions} repetitions × 2 sides`],
            ['Control run', p.control.url ? <ExtLink href={p.control.url}>{sideStatus(p.control)}</ExtLink> : sideStatus(p.control)],
            ['Candidate run', p.candidate.url ? <ExtLink href={p.candidate.url}>{sideStatus(p.candidate)}</ExtLink> : sideStatus(p.candidate)],
          ]}
        />
      ) : null}
      {at.commits.length ? (
        <ul className="eval-ui-commits">
          {at.commits.map((c) => <li key={c.sha}><code>{shortSha(c.sha)}</code> <span>{c.title}</span></li>)}
        </ul>
      ) : null}
      {at.summary ? <div className="eval-ui-prose eval-ui-md eval-ui-summary-text"><Markdown>{at.summary}</Markdown></div> : null}
      <Briefing text={at.briefing} />
    </details>
  )
}

/** What eval told Claude Code in an attempt: the whole briefing, folded. */
function Briefing({ text }: { text: string | null | undefined }) {
  if (!text) return null
  return (
    <details className="eval-ui-details">
      <summary>What Claude Code was told</summary>
      <pre className="eval-ui-log" tabIndex={0} aria-label="Briefing sent to Claude Code">{text}</pre>
    </details>
  )
}

/** The verdict in one sentence, what it hides, what to do, and the rest of the reason folded. */
/** The verdict as a number first; the sentence, the guardrails and the next step under it; the technical names folded. */
function VerdictPanel({ fix }: { fix: Fix }) {
  const [head, rest] = splitReason(verdictSentence(fix) ?? '')
  // an inconclusive proof's number can mislead: its reason leads
  const number = fix.verdict === 'inconclusive' ? null : verdictNumber(fix)
  const note = number ? verdictNote(fix) : null
  const guards = guardrailLine(fix)
  const slip = slipped(fix).length > 0
  const next = nextStep(fix)
  const c = fix.proof?.comparison
  const pr = fix.pull_request
  const toProof = () => document.getElementById(`eval-proof-${fix.id}`)?.scrollIntoView({ behavior: 'smooth', block: 'start' })
  return (
    <StatusPanel
      variant={fix.verdict === 'improved' && slip ? 'warn' : VERDICT_PANEL[fix.verdict!]}
      headline={<span className="eval-ui-verdict-number">{number ?? head}</span>}
      detail={
        <>
          {note ? <span className="eval-ui-verdict-line">{note}</span> : null}
          {guards ? (
            <span className="eval-ui-verdict-line eval-ui-inline">
              {slip ? <TriangleAlert size={16} aria-label="Warning" className="eval-ui-warnmark" /> : null}
              {guards}
            </span>
          ) : null}
          {next ? <span className="eval-ui-verdict-line">{next}</span> : null}
          <span className="eval-ui-actions eval-ui-verdict-actions">
            {pr && (pr.state ?? 'open') === 'open' ? (
              <Button asChild variant={fix.verdict === 'improved' ? 'primary' : 'secondary'} size="sm">
                <a href={pr.url} target="_blank" rel="noopener noreferrer">Review PR #{pr.number}<ExternalLink size={16} aria-hidden /></a>
              </Button>
            ) : null}
            {fix.proof ? <Button variant="secondary" size="sm" onClick={toProof}>See the proof</Button> : null}
          </span>
          <details className="eval-ui-details">
            <summary>Details</summary>
            <span className="eval-ui-wrap">
              {number ? head : null} {rest}
              {c ? <> Metric <code>{c.name}</code>{c.test ? ` · ${c.test}` : ''}{c.p_value !== null ? ` · p ${fmtP(c.p_value)}` : ''}.</> : null}
            </span>
          </details>
        </>
      }
    />
  )
}

/** "draft", " · merged", " · closed": what GitHub last said of the PR. */
function prState(pr: NonNullable<Fix['pull_request']>): string {
  if (pr.state === 'merged' || pr.state === 'closed') return ` · ${pr.state}`
  return pr.draft ? ' · draft' : ''
}

/** A row's one line: the change it made and its PR, or what is happening. */
function rowSummary(f: Fix): string {
  const c = f.proof?.comparison
  const change = f.status === 'done' && c && c.delta_pct !== null && f.verdict !== 'inconclusive' ? `${signedPct(c.delta_pct)} ${metricLabel(c.name)}` : null
  const pr = f.pull_request ? `PR #${f.pull_request.number}${prState(f.pull_request)}` : null
  return [change, pr].filter(Boolean).join(' · ') || f.stage_detail || 'No details yet'
}

/** A long note folds to its first line so it doesn't push the verdict and the proof out of sight. */
function LongText({ text }: { text: string }) {
  if (text.length <= 240) return <span className="eval-ui-wrap">{text}</span>
  return (
    <details className="eval-ui-details">
      <summary className="eval-ui-wrap">{text.slice(0, 160).trimEnd()}…</summary>
      <span className="eval-ui-wrap">{text}</span>
    </details>
  )
}

const VERDICT_PANEL: Record<Verdict, 'success' | 'info' | 'alert' | 'warn'> = {
  improved: 'success',
  no_change: 'info',
  regression: 'alert',
  inconclusive: 'warn',
}

function Proof({ fix, oppScenarios }: { fix: Fix; oppScenarios: number | null }) {
  const p = fix.proof
  if (!p) return null
  const pending = fix.verdict === null
  return (
    <>
      <p className="eval-ui-prose"><strong>{scopeSentence(p.scenarios.length, oppScenarios, p.repetitions)}</strong></p>
      <ProofCharts p={p} />
      <div className="eval-ui-rule">
        <span className="eval-ui-label">Decision rule</span>
        <p className="eval-ui-prose">{proofRule(p.rule)}</p>
      </div>
      {pending ? <p className="eval-ui-hint">No verdict yet: it comes when both sides have finished and been read.</p> : null}
      <Facts
        rows={[
          ['Control', <>origin/main at <code>{shortSha(p.control.commit)}</code> when the fix started</>],
          ['Candidate', <>the fix&rsquo;s commit <code>{shortSha(p.candidate.commit)}</code></>],
          ['Scenarios', p.scenarios.length ? <span className="eval-ui-mono-list">{p.scenarios.map((s) => <code key={s}>{s}</code>)}</span> : 'unknown'],
          ['Size', `${p.scenarios.length} scenario${p.scenarios.length === 1 ? '' : 's'} × ${p.repetitions} repetitions × 2 sides, ${p.model}`],
          ['Proof cost', p.cost_usd === null && pending ? 'known once the runs are read' : `${fmtUsd(p.cost_usd)} (model cost of both E2E sides)`],
        ]}
      />
      <TableViewport>
        <TableFrame>
          <Table density="compact" aria-label="Proof runs">
            <TableHeader>
              <TableRow><TableHead>Side</TableHead><TableHead>Harness commit</TableHead><TableHead>E2E run</TableHead><TableHead>Cases read</TableHead></TableRow>
            </TableHeader>
            <TableBody>
              <SideRow label="Control" s={p.control} />
              <SideRow label="Candidate" s={p.candidate} />
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>

      <h4 className="eval-ui-subtitle">Main metric</h4>
      {p.comparison ? <ComparisonTable rows={[p.comparison]} /> : <p className="eval-ui-hint">Pending: compared once both sides are read.</p>}
      {p.secondary.length ? (
        <>
          <h4 className="eval-ui-subtitle">Other metrics</h4>
          <ComparisonTable rows={p.secondary} />
        </>
      ) : null}
      {p.by_scenario?.length ? (
        <>
          <h4 className="eval-ui-subtitle">By scenario</h4>
          <ScenarioTable rows={p.by_scenario} />
        </>
      ) : null}
      <h4 className="eval-ui-subtitle">Guardrails (must not get worse)</h4>
      <TableViewport>
        <TableFrame>
          <Table density="compact" aria-label="Guardrails">
            <TableHeader>
              <TableRow><TableHead>Guardrail</TableHead><TableHead>Control</TableHead><TableHead>Candidate</TableHead><TableHead>Result</TableHead></TableRow>
            </TableHeader>
            <TableBody>
              {p.guardrails.length
                ? p.guardrails.map((g) => (
                    <TableRow key={g.name}>
                      <TableCell>{g.name}</TableCell>
                      <TableCell className="eval-ui-num">{fmtNum(g.control, 2)}</TableCell>
                      <TableCell className="eval-ui-num">{fmtNum(g.candidate, 2)}</TableCell>
                      <TableCell>{g.ok ? 'Held' : 'Got worse'}</TableCell>
                    </TableRow>
                  ))
                : GUARDRAIL_NAMES.map((name) => (
                    <TableRow key={name}>
                      <TableCell>{name}</TableCell>
                      <TableCell className="eval-ui-num">pending</TableCell>
                      <TableCell className="eval-ui-num">pending</TableCell>
                      <TableCell>pending</TableCell>
                    </TableRow>
                  ))}
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>
      {(() => {
        const note = smokeNote(p.guardrails, p.comparison?.candidate.n ?? 0)
        return note ? <p className="eval-ui-hint">{note}</p> : null
      })()}
    </>
  )
}

function SideRow({ label, s }: { label: string; s: ProofSide }) {
  const state = sideStatus(s)
  return (
    <TableRow>
      <TableCell>{label}</TableCell>
      <TableCell><code>{shortSha(s.commit)}</code></TableCell>
      <TableCell>
        {s.url ? <ExtLink href={s.url}>{state}</ExtLink> : state}
      </TableCell>
      <TableCell className="eval-ui-num">{s.cases}</TableCell>
    </TableRow>
  )
}

function SideCell({ s }: { s: MetricComparison['control'] }) {
  return (
    <>
      {fmtMean(s.mean)} <span className="eval-ui-hint">(sd {fmtMean(s.sd)}, n = {s.n})</span>
    </>
  )
}

function ComparisonTable({ rows }: { rows: MetricComparison[] }) {
  return (
    <>
      <TableViewport>
        <TableFrame>
          <Table density="compact" aria-label="Metric comparison">
            <TableHeader>
              <TableRow>
                <TableHead>Metric</TableHead>
                <TableHead>Control mean</TableHead>
                <TableHead>Candidate mean</TableHead>
                <TableHead>Change</TableHead>
                <TableHead>p-value (test)</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((c) => (
                <TableRow key={c.name}>
                  <TableCell>{c.name} <span className="eval-ui-hint">{c.unit}</span></TableCell>
                  <TableCell className="eval-ui-num"><SideCell s={c.control} /></TableCell>
                  <TableCell className="eval-ui-num"><SideCell s={c.candidate} /></TableCell>
                  <TableCell className="eval-ui-num">{fmtPct(c.delta_pct)}</TableCell>
                  <TableCell className="eval-ui-num">{isSize(c) ? <span className="eval-ui-hint" title="One value in every case of each side: a size, not a sample">none (no spread)</span> : <>{fmtP(c.p_value)} <span className="eval-ui-hint">{c.test}</span></>}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>
      <details className="eval-ui-details">
        <summary>Per-case values</summary>
        {rows.map((c) => (
          <div key={c.name} className="eval-ui-values">
            <strong>{c.name}</strong>
            <span>Control: <code>{(c.control.values ?? []).map((v) => fmtMean(v)).join(', ') || '—'}</code></span>
            <span>Candidate: <code>{(c.candidate.values ?? []).map((v) => fmtMean(v)).join(', ') || '—'}</code></span>
          </div>
        ))}
      </details>
    </>
  )
}

function ScenarioTable({ rows }: { rows: ScenarioProof[] }) {
  return (
    <>
      <TableViewport>
        <TableFrame>
          <Table density="compact" aria-label="Proof by scenario">
            <TableHeader>
              <TableRow>
                <TableHead>Scenario</TableHead>
                <TableHead>Pattern in CI</TableHead>
                <TableHead>Control passed, mean</TableHead>
                <TableHead>Candidate passed, mean</TableHead>
                <TableHead>p in this scenario</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((r) => (
                <TableRow key={r.scenario}>
                  <TableCell><code>{r.scenario}</code></TableCell>
                  <TableCell className="eval-ui-num">
                    {pct0(r.baseline_rate)} <span className="eval-ui-hint">of {r.baseline_cases} cases</span>
                  </TableCell>
                  <TableCell className="eval-ui-num">{r.control.passed}/{r.control.n}, {fmtMean(r.control.mean)}</TableCell>
                  <TableCell className="eval-ui-num">{r.candidate.passed}/{r.candidate.n}, {fmtMean(r.candidate.mean)}</TableCell>
                  <TableCell className="eval-ui-num">{fmtP(r.p_value ?? null)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>
      {rows.some((r) => r.control.values?.length || r.candidate.values?.length) ? (
        <details className="eval-ui-details">
          <summary>Per-case values by scenario</summary>
          {rows.map((r) => (
            <div key={r.scenario} className="eval-ui-values">
              <strong>{r.scenario}</strong>
              <span>Control: <code>{(r.control.values ?? []).map((v) => fmtMean(v)).join(', ') || '—'}</code></span>
              <span>Candidate: <code>{(r.candidate.values ?? []).map((v) => fmtMean(v)).join(', ') || '—'}</code></span>
            </div>
          ))}
        </details>
      ) : null}
      {rows.map((r) => {
        const n = scenarioNotes(r)
        return n.weak || n.common ? (
          <p key={r.scenario} className="eval-ui-hint eval-ui-flag">
            <code>{r.scenario}</code>: {[n.weak, n.common].filter(Boolean).join('. ')}
          </p>
        ) : null
      })}
    </>
  )
}

/** One dot per case, control and candidate: the main metric per scenario (or overall), and tokens. */
function ProofCharts({ p }: { p: NonNullable<Fix['proof']> }) {
  const c = p.comparison
  if (!c) return null
  const what = metricLabel(c.name)
  const title = what.charAt(0).toUpperCase() + what.slice(1)
  const delta = (a: number | null, b: number | null) => (a && b !== null ? signedPct(((b - a) / a) * 100) : null)
  const still = (xs: number[]) => xs.length > 2 && xs.every((x) => x === xs[0])
  const scenarios = p.by_scenario.filter((r) => r.control.values?.length || r.candidate.values?.length)
  const main =
    scenarios.length > 1
      ? scenarios.map((r) => {
          const cv = r.control.values ?? []
          const dv = r.candidate.values ?? []
          return {
            key: r.scenario,
            title: `${title} · ${r.scenario}`,
            note: [delta(r.control.mean, r.candidate.mean), still(cv) && still(dv) ? 'same in every case' : `p ${fmtP(r.p_value ?? null)}`].filter(Boolean).join(' · '),
            control: cv,
            candidate: dv,
          }
        })
      : [{ key: 'main', title: `${title} per case`, note: [c.delta_pct !== null ? signedPct(c.delta_pct) : null, isSize(c) ? 'same in every case' : `p ${fmtP(c.p_value)}`].filter(Boolean).join(' · '), control: c.control.values, candidate: c.candidate.values }]
  const tokens = p.secondary.find((s) => s.name === 'tokens')
  if (!main.some((m) => m.control.length || m.candidate.length)) return null
  return (
    <>
      <ChartLegend />
      <div className="eval-ui-charts">
        {main.map((m) => <DotChart key={m.key} title={m.title} note={m.note} control={m.control} candidate={m.candidate} unit={c.unit} />)}
        {tokens && (tokens.control.values.length || tokens.candidate.values.length) ? (
          <DotChart
            title="Tokens per case"
            note={[tokens.delta_pct !== null ? signedPct(tokens.delta_pct) : null, `p ${fmtP(tokens.p_value)}`].filter(Boolean).join(' · ')}
            control={tokens.control.values}
            candidate={tokens.candidate.values}
            unit={tokens.unit}
          />
        ) : null}
      </div>
    </>
  )
}
