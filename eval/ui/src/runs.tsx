import {
  Button,
  Chip,
  EmptyState,
  List,
  ListItem,
  Select,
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
} from '@iii-dev/console-ui'
import { ArrowLeft, History } from 'lucide-react'
import { useState } from 'react'
import type { EvalApi } from './api'
import { fmtDateTime, fmtFixed, fmtNum, fmtUsd, proofAttempt, proofOrigin, resultLabel, shortSha } from './model'
import { ErrorPanel, ExtLink, Facts, Num, Section, useLoad } from './shared'
import type { Case, Metrics, Run, RunSource } from './types'

const PAGE = 50

export function RunsTab({
  api,
  narrow,
  caseKey,
  setCaseKey,
  openFix,
}: {
  api: EvalApi
  narrow: boolean
  caseKey: string | null
  setCaseKey: (key: string | null) => void
  openFix: (id: string) => void
}) {
  const [run, setRun] = useState<Run | null>(null)
  if (caseKey) {
    return <CaseView api={api} caseKey={caseKey} onRun={setRun} onBack={() => setCaseKey(null)} backLabel={run ? 'Campaign' : 'Campaigns'} />
  }
  if (run) return <RunView api={api} run={run} onBack={() => setRun(null)} openCase={setCaseKey} openFix={openFix} />
  return <RunList api={api} narrow={narrow} onOpen={setRun} openFix={openFix} />
}

function passed(r: Run): string {
  return r.cases_total === 0 && r.source === 'proof' ? 'failed before any case' : `${r.cases_passed} / ${r.cases_total}`
}

const sourceLabel = (r: Run) => {
  const a = proofAttempt(r.request)
  return r.source === 'ci' ? 'CI' : `Proof${a ? ` · attempt ${a}` : ''}`
}

function RunList({ api, narrow, onOpen, openFix }: { api: EvalApi; narrow: boolean; onOpen: (r: Run) => void; openFix: (id: string) => void }) {
  const [source, setSource] = useState<RunSource | 'all'>('all')
  const [limit, setLimit] = useState(PAGE)
  const runs = useLoad(() => api.runs({ limit, offset: 0, ...(source === 'all' ? {} : { source }) }), [limit, source])
  const rows = runs.data?.runs ?? []
  const ciCount = useLoad(() => api.runs({ limit: 1, offset: 0, source: 'ci' }), [])
  const proofCount = useLoad(() => api.runs({ limit: 1, offset: 0, source: 'proof' }), [])
  const split = source === 'all' && ciCount.data && proofCount.data ? ` (${ciCount.data.total} CI, ${proofCount.data.total} proof)` : ''

  return (
    <div className="eval-ui-scroll">
      <div className="eval-ui-toolbar">
        <span className="eval-ui-hint">
          {runs.data ? `Showing ${rows.length} of ${runs.data.total} campaigns${split}` : ' '}
        </span>
        <Select<RunSource | 'all'>
          aria-label="Source"
          value={source}
          options={[
            { value: 'all', label: 'All sources' },
            { value: 'ci', label: 'CI campaigns' },
            { value: 'proof', label: 'Fix proofs' },
          ]}
          onChange={(v) => {
            setSource(v)
            setLimit(PAGE)
          }}
        />
      </div>
      <p className="eval-ui-hint">Proof campaigns are not part of the analysis.</p>
      {runs.loading ? (
        <div className="eval-ui-skeletons" aria-busy="true">{[0, 1, 2, 3, 4].map((i) => <Skeleton key={i} className="eval-ui-skel-row" />)}</div>
      ) : runs.error && !runs.data ? (
        <ErrorPanel headline="Could not load campaigns" message={runs.error} onRetry={runs.reload} />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={History}
          title="No campaigns read yet"
          description="Campaigns are the E2E runs from CI. Use “Read now” on the Opportunities tab to fetch them from GitHub; they will be listed here with their results."
        />
      ) : narrow ? (
        <List aria-label="Campaigns">
          {rows.map((r) => (
            <ListItem
              key={r.gh_run_id}
              label={`${r.suite} · ${r.model}`}
              description={
                <span className="eval-ui-row-meta">
                  <span>{fmtDateTime(r.created_at)} · {passed(r)} cases passed</span>
                  <span>{fmtNum(r.tokens_per_case === null ? null : Math.round(r.tokens_per_case))} tokens/case · {fmtFixed(r.errors_per_case, 1)} errors/case</span>
                </span>
              }
              trailing={<SourceChip r={r} openFix={openFix} />}
              onClick={() => onOpen(r)}
            />
          ))}
        </List>
      ) : (
        <TableViewport>
          <TableFrame>
            <Table aria-label="Campaigns">
              <TableHeader>
                <TableRow>
                  <TableHead>Date</TableHead>
                  <TableHead>Suite</TableHead>
                  <TableHead>Model</TableHead>
                  <TableHead>Harness build</TableHead>
                  <TableHead>Cases passed</TableHead>
                  <TableHead>Tokens/case</TableHead>
                  <TableHead>Errors/case</TableHead>
                  <TableHead>Source</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((r) => (
                  <TableRow key={r.gh_run_id} interactive tabIndex={0} onClick={() => onOpen(r)} onKeyDown={(e) => e.key === 'Enter' && onOpen(r)}>
                    <TableCell>{fmtDateTime(r.created_at)}</TableCell>
                    <TableCell>{r.suite}</TableCell>
                    <TableCell><code>{r.model}</code></TableCell>
                    <TableCell><code>{shortSha(r.harness_build)}</code></TableCell>
                    <TableCell className="eval-ui-num">{passed(r)}</TableCell>
                    <TableCell className="eval-ui-num">{fmtNum(r.tokens_per_case === null ? null : Math.round(r.tokens_per_case))}</TableCell>
                    <TableCell className="eval-ui-num">{fmtFixed(r.errors_per_case, 1)}</TableCell>
                    <TableCell><SourceChip r={r} openFix={openFix} /></TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </TableFrame>
        </TableViewport>
      )}
      {runs.data && rows.length < runs.data.total ? (
        <div className="eval-ui-actions">
          <Button variant="secondary" onClick={() => setLimit(limit + PAGE)}>Show more</Button>
        </div>
      ) : null}
    </div>
  )
}

function SourceChip({ r, openFix }: { r: Run; openFix: (id: string) => void }) {
  const o = proofOrigin(r)
  return (
    <span className="eval-ui-source">
      <Chip>{sourceLabel(r)}</Chip>
      {o ? (
        <>
          <span className="eval-ui-hint"
            >{o.side ?? ''} of</span>
          <Button
            variant="ghost"
            size="sm"
            className="eval-ui-textlink"
            onClick={(e) => {
              e.stopPropagation()
              openFix(o.fixId)
            }}
            onKeyDown={(e) => e.stopPropagation()}
          >
            <code>{o.fixId}</code>
          </Button>
        </>
      ) : null}
    </span>
  )
}

/** The cases of one campaign: the API has no list-by-run call, so each key is fetched (a few at a time). */
async function loadCases(api: EvalApi, keys: string[]): Promise<Case[]> {
  const out: Case[] = []
  for (let i = 0; i < keys.length; i += 6) {
    const chunk = await Promise.all(keys.slice(i, i + 6).map((k) => api.runCase(k)))
    out.push(...chunk.map((c) => c.case))
  }
  return out
}

function RunView({ api, run, onBack, openCase, openFix }: { api: EvalApi; run: Run; onBack: () => void; openCase: (k: string) => void; openFix: (id: string) => void }) {
  const cases = useLoad(() => loadCases(api, run.case_keys), [run.gh_run_id])
  return (
    <div className="eval-ui-scroll">
      <Button variant="ghost" size="sm" className="eval-ui-back" onClick={onBack}>
        <ArrowLeft size={16} aria-hidden /> Campaigns
      </Button>
      <article className="eval-ui-detail">
        <h2 className="eval-ui-title">{run.suite} · {run.model}</h2>
        {run.ingest_error ? <StatusPanel variant="warn" headline="This campaign was only partly read" detail={<span className="eval-ui-wrap">{run.ingest_error}</span>} /> : null}
        <Facts
          rows={[
            ['Date', fmtDateTime(run.created_at)],
            ['Result', run.cases_total === 0 && run.source === 'proof' ? `${run.conclusion}: failed before any case` : `${run.conclusion}, ${passed(run)} cases passed`],
            ['Harness build', <code title={run.harness_build ?? undefined}>{shortSha(run.harness_build)}</code>],
            ['Tokens per case', fmtNum(run.tokens_per_case, 0)],
            ['Errors per case', fmtNum(run.errors_per_case, 1)],
            ['Source', run.proof ? (
              <>{sourceLabel(run)}, {run.proof.side} side of <Button variant="ghost" size="sm" onClick={() => openFix(run.proof!.fix_id)}><code>{run.proof.fix_id}</code></Button></>
            ) : 'CI campaign'],
            ['GitHub', <ExtLink href={run.url}>Open run {run.gh_run_id}</ExtLink>],
          ]}
        />
        <Section title={`Cases (${run.case_keys.length})`} hint="One case is one scenario run once. Open one for all its metrics.">
          {cases.loading ? (
            <div className="eval-ui-skeletons" aria-busy="true">{[0, 1, 2].map((i) => <Skeleton key={i} className="eval-ui-skel-row" />)}</div>
          ) : cases.error && !cases.data ? (
            <ErrorPanel headline="Could not load the cases" message={cases.error} onRetry={cases.reload} />
          ) : (cases.data ?? []).length === 0 ? (
            <p className="eval-ui-hint">No case was stored for this campaign.</p>
          ) : (
            <TableViewport>
              <TableFrame>
                <Table density="compact" aria-label="Cases">
                  <TableHeader>
                    <TableRow>
                      <TableHead>Scenario</TableHead><TableHead>Repetition</TableHead><TableHead>Result (points)</TableHead><TableHead>Tokens</TableHead><TableHead>Errors</TableHead><TableHead>Steps</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(cases.data ?? []).map((c) => (
                      <TableRow key={c.key} interactive tabIndex={0} onClick={() => openCase(c.key)} onKeyDown={(e) => e.key === 'Enter' && openCase(c.key)}>
                        <TableCell><code>{c.scenario_id}</code></TableCell>
                        <TableCell className="eval-ui-num">{c.repetition === null ? '—' : c.repetition}</TableCell>
                        <TableCell>{resultLabel(c, false)}</TableCell>
                        <TableCell className="eval-ui-num"><Num n={c.metrics.tokens} /></TableCell>
                        <TableCell className="eval-ui-num">{c.metrics.call_errors}</TableCell>
                        <TableCell className="eval-ui-num">{c.metrics.steps}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </TableFrame>
            </TableViewport>
          )}
        </Section>
      </article>
    </div>
  )
}

const METRIC_GROUPS: { title: string; rows: [keyof Metrics, string, string][] }[] = [
  {
    title: 'Tokens',
    rows: [
      ['tokens', 'Tokens', 'Input not read from cache plus output. The number the E2E reports.'],
      ['input_uncached', 'Input, not cached', 'Prompt tokens billed in full.'],
      ['cache_read', 'Input, read from cache', 'Not counted in Tokens.'],
      ['output', 'Output', 'Tokens the model wrote.'],
      ['reasoning', 'Reasoning', 'Part of the output spent thinking.'],
      ['first_step_uncached', 'First step input', 'Uncached prompt of the first step: the cost of starting.'],
      ['prefix_changes', 'Prefix changes', 'Times the cached prefix (system prompt or tools) changed between steps.'],
    ],
  },
  {
    title: 'Behavior',
    rows: [
      ['steps', 'Steps', 'Model turns.'],
      ['calls', 'Function calls', 'Calls the model made.'],
      ['call_errors', 'Failed calls', 'Calls that returned an error.'],
      ['repeated_calls', 'Repeated calls', 'Same function and same payload as an earlier call.'],
      ['rediscoveries', 'Rediscoveries', 'Asked for contracts it already had.'],
      ['notices', 'Harness notices', 'Warnings the Harness added to the conversation.'],
      ['notice_chars', 'Notice characters', 'Size of those notices.'],
      ['result_chars', 'Result characters', 'Size of all function results.'],
    ],
  },
]

function CaseView({ api, caseKey, onRun, onBack, backLabel }: { api: EvalApi; caseKey: string; onRun: (r: Run) => void; onBack: () => void; backLabel: string }) {
  const got = useLoad(async () => {
    const r = await api.runCase(caseKey)
    onRun(r.run)
    return r
  }, [caseKey])
  const back = (
    <Button variant="ghost" size="sm" className="eval-ui-back" onClick={onBack}>
      <ArrowLeft size={16} aria-hidden /> {backLabel}
    </Button>
  )
  if (got.loading) return <div className="eval-ui-scroll">{back}<div className="eval-ui-skeletons" aria-busy="true"><Skeleton className="eval-ui-skel-row" /><Skeleton className="eval-ui-skel-row" /></div></div>
  if (!got.data) return <div className="eval-ui-scroll">{back}<ErrorPanel headline="Could not load this case" message={got.error ?? 'Unknown error'} onRetry={got.reload} /></div>
  const { case: c, run } = got.data
  const m = c.metrics
  const fns = Object.entries(m.by_function).sort((a, b) => b[1].calls - a[1].calls)
  const errs = Object.entries(m.errors_by_signature).sort((a, b) => b[1] - a[1])
  const notices = Object.entries(m.notice_chars_by_kind).sort((a, b) => b[1] - a[1])

  return (
    <div className="eval-ui-scroll">
      {back}
      <article className="eval-ui-detail">
        <div className="eval-ui-chips"><Chip tone={c.passed ? 'success' : 'danger'}>{c.passed ? 'Passed' : 'Failed'}</Chip></div>
        <h2 className="eval-ui-title"><code>{c.scenario_id}</code></h2>
        <Facts
          rows={[
            ['Result', resultLabel(c)],
            ['Repetition', c.repetition === null ? '—' : String(c.repetition)],
            ['Model', <code>{c.model}</code>],
            ['Harness build', <code title={c.harness_build ?? undefined}>{shortSha(c.harness_build)}</code>],
            ['Started', fmtDateTime(c.started_at)],
            ['Campaign', <ExtLink href={run.url}>{run.suite} · run {run.gh_run_id}</ExtLink>],
          ]}
        />

        <Section title="Criteria" hint="What the E2E checked for this scenario.">
          {c.criteria.length === 0 ? <p className="eval-ui-hint">No criteria were recorded.</p> : (
            <ul className="eval-ui-criteria">
              {c.criteria.map((k) => (
                <li key={k.id}>
                  <div className="eval-ui-evidence__head"><code>{k.id}</code> <Chip tone={k.outcome === 'passed' ? 'success' : 'danger'}>{k.outcome}</Chip> <span className="eval-ui-hint">{k.awarded} / {k.possible} points</span></div>
                  <p className="eval-ui-prose">{k.summary}</p>
                </li>
              ))}
            </ul>
          )}
        </Section>

        {METRIC_GROUPS.map((g) => (
          <Section key={g.title} title={g.title}>
            <Facts rows={g.rows.map(([k, label, help]) => [label, <span key={k}><Num n={m[k] as number} /> <span className="eval-ui-hint">{help}</span></span>])} />
            {g.title === 'Tokens' ? <Facts rows={[['Cost (notional)', fmtUsd(m.cost_usd)]]} /> : null}
          </Section>
        ))}

        <Section title="By function" hint="Every function the model called in this case.">
          {fns.length === 0 ? <p className="eval-ui-hint">No function was called.</p> : (
            <TableViewport><TableFrame>
              <Table density="compact" aria-label="Calls by function">
                <TableHeader><TableRow><TableHead>Function</TableHead><TableHead>Calls</TableHead><TableHead>Errors</TableHead><TableHead>Repeats</TableHead><TableHead>Result chars</TableHead></TableRow></TableHeader>
                <TableBody>
                  {fns.map(([name, s]) => (
                    <TableRow key={name}>
                      <TableCell><code>{name}</code></TableCell>
                      <TableCell className="eval-ui-num">{s.calls}</TableCell>
                      <TableCell className="eval-ui-num">{s.errors}</TableCell>
                      <TableCell className="eval-ui-num">{s.repeats}</TableCell>
                      <TableCell className="eval-ui-num"><Num n={s.result_chars} /></TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableFrame></TableViewport>
          )}
        </Section>

        <Section title="Errors by signature" hint="Failed calls grouped by function and error.">
          {errs.length === 0 ? <p className="eval-ui-hint">No call failed in this case.</p> : (
            <ul className="eval-ui-kv">{errs.map(([sig, n]) => <li key={sig}><code className="eval-ui-wrap">{sig}</code><span className="eval-ui-num">{n}</span></li>)}</ul>
          )}
        </Section>

        {notices.length ? (
          <Section title="Harness notices" hint="Characters of notice text added to the conversation, by kind.">
            <ul className="eval-ui-kv">{notices.map(([k, n]) => <li key={k}><code className="eval-ui-wrap">{k}</code><span className="eval-ui-num"><Num n={n} /></span></li>)}</ul>
          </Section>
        ) : null}
      </article>
    </div>
  )
}
