import {
  Button,
  Chip,
  SegmentedControl,
  Select,
  EmptyState,
  List,
  ListGroupLabel,
  ListItem,
  ShadcnTextarea,
  Skeleton,
  StatusDot,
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
import { Lightbulb } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { EvalApi } from './api'
import {
  fmtDateTime,
  fixStateLine,
  fmtDay,
  fmtNum,
  fmtShare,
  fmtFixed,
  fmtUsd,
  GROUP_LABEL,
  GROUP_ORDER,
  type GroupFilter,
  humanTitle,
  rankOpportunities,
  totalLabel,
  impactLabel,
  quotaLine,
  readingView,
  splitList,
  firstParagraph,
  probeLine,
  typicalCost,
  wantsTargeted,
} from './model'

import { ScenarioField } from './fixes'
import { ErrorPanel, ExtLink, Facts, OppChip, Section, Split, useAct, useLoad } from './shared'
import type { Config, Fix, Opportunity, ScenarioRate, TargetedScenario } from './types'

export interface Nav {
  openFix: (id: string) => void
  openOpportunity: (id: string) => void
  openCase: (key: string) => void
}

export function OpportunitiesTab({ api, narrow, nav, selected, setSelected }: { api: EvalApi; narrow: boolean; nav: Nav; selected: string | null; setSelected: (id: string | null) => void }) {
  const watchUntil = useRef(0)
  const cfg = useLoad(api.config, [], (d) => (d?.ingest.state === 'reading' || Date.now() < watchUntil.current ? 2000 : false))
  const opps = useLoad(api.opportunities, [])
  const read = useAct()
  const fixList = useLoad(api.fixes, [])
  const fixById = Object.fromEntries((fixList.data?.fixes ?? []).map((f) => [f.id, f]))
  const [details, setDetails] = useState(false)
  const [filter, setFilter] = useState<GroupFilter>('all')
  const [open, setOpen] = useState({ tried: false, caveat: false, dismissed: false })

  // A finished read changes the data under the list.
  const finished = cfg.data?.ingest.last_finished_at ?? null
  const seen = useRef<string | null | undefined>(undefined)
  useEffect(() => {
    if (seen.current !== undefined && seen.current !== finished) opps.reload()
    seen.current = finished
  }, [finished])

  const ingest = cfg.data?.ingest
  const view = ingest ? readingView(ingest) : null
  const blocked = view?.blocked ?? null
  const reading = ingest?.state === 'reading'
  const [notStarted, setNotStarted] = useState<string | null>(null)
  const readNow = async () => {
    watchUntil.current = Date.now() + 8000
    setNotStarted(null)
    const res = await read.act('read', api.ingest)
    if (res && !res.started) setNotStarted(res.reason ?? 'The read did not start.')
    if (res) cfg.reload()
  }

  const win = opps.data?.window
  const list = opps.data?.opportunities ?? []
  const current = list.find((o) => o.id === selected) ?? null

  const header = (
    <header className="eval-ui-summary">
      <div className="eval-ui-summary__text">
        <p className="eval-ui-summary__line">
          {win && win.runs === 0 ? (
            'No campaigns analyzed yet'
          ) : win ? (
            <>
              <strong>{fmtNum(win.runs)}</strong> campaigns · <strong>{fmtNum(win.cases)}</strong> cases analyzed
              {narrow && !details ? null : <>, from {fmtDay(win.from)} to {fmtDay(win.to)}</>}
            </>
          ) : opps.error ? (
            'Analysis unavailable'
          ) : (
            <Skeleton className="eval-ui-skel-line" />
          )}
        </p>
        {view ? (
          <p className="eval-ui-status">
            <StatusDot tone={view.tone} pulse={reading} aria-hidden />
            <span className="eval-ui-wrap">{view.text}</span>
          </p>
        ) : (
          <p className="eval-ui-hint">{cfg.error ? 'Reading state unavailable.' : ' '}</p>
        )}
        <Button variant="ghost" size="sm" className="eval-ui-fold" aria-expanded={details} onClick={() => setDetails(!details)}>
          {details ? 'Hide details' : 'Details'}
        </Button>
        {details && ingest?.state !== 'paused' && quotaLine(ingest?.quota ?? null) ? <p className="eval-ui-hint">{quotaLine(ingest?.quota ?? null)}</p> : null}
      </div>
      <Button variant="secondary" onClick={readNow} disabled={blocked !== null || read.busy === 'read'} title={blocked ?? undefined}>
        {reading ? 'Reading…' : 'Read now'}
      </Button>
    </header>
  )

  const banners = (
    <>
      {read.error ? <ErrorPanel headline="Could not start reading" message={read.error} /> : null}
      {cfg.error && !cfg.data ? <ErrorPanel headline="Could not read the ingest state" message={cfg.error} onRetry={cfg.reload} /> : null}
      {notStarted ? <StatusPanel variant="info" headline="The read did not start" detail={<span className="eval-ui-wrap">{notStarted}</span>} /> : null}
    </>
  )

  let listBody
  if (opps.loading) {
    listBody = (
      <div className="eval-ui-skeletons" aria-busy="true">
        {[0, 1, 2, 3].map((i) => (
          <Skeleton key={i} className="eval-ui-skel-row" />
        ))}
      </div>
    )
  } else if (opps.error && !opps.data) {
    listBody = <ErrorPanel headline="Could not load opportunities" message={opps.error} onRetry={opps.reload} />
  } else if (list.length === 0) {
    listBody =
      win && win.runs > 0 ? (
        <EmptyState
          icon={Lightbulb}
          title="No opportunities in this window"
          description="A pattern becomes an opportunity when it repeats at least twice in at least two cases. Read again later, or widen the window in Settings."
        />
      ) : (
        <EmptyState
          icon={Lightbulb}
          title="No campaigns read yet"
          description="Opportunities come from the Harness E2E campaigns that run in CI. Read them to find calls that fail and tokens that are wasted."
          action={blocked ? undefined : { label: 'Read now', onClick: readNow }}
        />
      )
  } else {
    const ranked = rankOpportunities(list, filter)
    const fxLine = (o: Opportunity) => {
      const fx = fixStateLine(o, fixById)
      return fx ? (
        <p className="eval-ui-hint eval-ui-fxline">
          {fx.label} · <Button variant="ghost" size="sm" className="eval-ui-textlink" onClick={(e) => { e.stopPropagation(); nav.openFix(fx.fixId) }}><code>{fx.fixId}</code></Button>{fx.suffix}
        </p>
      ) : null
    }
    // narrow: one card per opportunity, its numbers as chips
    const card = (o: Opportunity) => (
      <div key={o.id} className="eval-ui-oprow">
        <ListItem
          selected={o.id === selected}
          label={humanTitle(o.title)}
          description={
            <span className="eval-ui-row-meta">
              <span className="eval-ui-sig">{o.key}</span>
              <span className="eval-ui-nums">
                <Chip>{o.metric.cases_affected} / {o.metric.cases_total} cases</Chip>
                <Chip>{o.scenarios.length} scen.</Chip>
                <Chip>{totalShort(o)}</Chip>
              </span>
              {o.caveat ? <span className="eval-ui-caveat">{o.caveat}</span> : null}
            </span>
          }
          trailing={o.status === 'open' ? undefined : <OppChip status={o.status} />}
          onClick={() => setSelected(o.id)}
        />
        {fxLine(o)}
      </div>
    )
    // wide: a table, its numbers in columns
    const table = (items: Opportunity[], label: string) => (
      <TableViewport key={label}>
        <TableFrame>
          <Table density="compact" aria-label={label} className="eval-ui-optable">
            <TableHeader>
              <TableRow>
                <TableHead>Opportunity</TableHead>
                <TableHead className="eval-ui-right eval-ui-col-cases">Cases</TableHead>
                <TableHead className="eval-ui-right eval-ui-col-n">Scen.</TableHead>
                <TableHead className="eval-ui-right eval-ui-col-total">Total</TableHead>
                <TableHead className="eval-ui-col-status">Status</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {items.map((o) => (
                <TableRow key={o.id} interactive selected={o.id === selected} onClick={() => setSelected(o.id)}>
                  <TableCell>
                    <Button variant="ghost" size="sm" className="eval-ui-textlink eval-ui-rowtitle" aria-current={o.id === selected ? 'true' : undefined} onClick={(e) => { e.stopPropagation(); setSelected(o.id) }}>{humanTitle(o.title)}</Button>
                    <span className="eval-ui-sig">{o.key}</span>
                    {o.caveat ? <span className="eval-ui-caveat">{o.caveat}</span> : null}
                    {fxLine(o)}
                  </TableCell>
                  <TableCell className="eval-ui-num eval-ui-right">{o.metric.cases_affected} / {o.metric.cases_total}<span className="eval-ui-sub">{fmtShare(o.metric.cases_affected, o.metric.cases_total)}</span></TableCell>
                  <TableCell className="eval-ui-num eval-ui-right">{o.scenarios.length}</TableCell>
                  <TableCell className="eval-ui-num eval-ui-right">{totalShort(o)}</TableCell>
                  <TableCell><OppChip status={o.status} /></TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>
    )
    const rows = (items: Opportunity[], headings: boolean) => {
      if (narrow) {
        return items.map((o, i) => (
          <div key={o.id}>
            {headings && (i === 0 || items[i - 1].group !== o.group) ? <ListGroupLabel>{GROUP_LABEL[o.group]}</ListGroupLabel> : null}
            {card(o)}
          </div>
        ))
      }
      if (!headings) return items.length ? table(items, 'Opportunities') : null
      return GROUP_ORDER.map((g) => {
        const mine = items.filter((o) => o.group === g)
        return mine.length ? (
          <div key={g}>
            <ListGroupLabel>{GROUP_LABEL[g]}</ListGroupLabel>
            {table(mine, GROUP_LABEL[g])}
          </div>
        ) : null
      })
    }
    const fold = (key: 'tried' | 'caveat' | 'dismissed', label: string, items: Opportunity[]) =>
      items.length === 0 ? null : (
        <>
          <Button variant="ghost" size="sm" className="eval-ui-fold" aria-expanded={open[key]} onClick={() => setOpen({ ...open, [key]: !open[key] })}>
            {open[key] ? 'Hide' : 'Show'} {label}
          </Button>
          {open[key] ? rows(items, false) : null}
        </>
      )
    listBody = (
      <>
        <SegmentedControl<GroupFilter>
          variant="tabs"
          aria-label="Filter by group"
          value={filter}
          onChange={setFilter}
          options={[
            { value: 'all', icon: false, label: 'All' },
            { value: 'reliability', icon: false, label: 'Reliability' },
            { value: 'efficiency', icon: false, label: 'Efficiency' },
            { value: 'quality', icon: false, label: 'Quality' },
          ]}
        />
        <p className="eval-ui-hint">Pick one to see the evidence and fix it. Biggest estimated total first.</p>
        <List aria-label="Opportunities">
          {rows(ranked.main, filter === 'all')}
          {ranked.main.length === 0 && ranked.tried.length === 0 && ranked.caveat.length === 0 && ranked.dismissed.length === 0 ? <p className="eval-ui-hint">Nothing in this group.</p> : null}
          {fold('tried', `${ranked.tried.length} already tried without an improvement`, ranked.tried)}
          {fold('caveat', `${ranked.caveat.length} more that are by design, fixture noise or too small`, ranked.caveat)}
          {fold('dismissed', `${ranked.dismissed.length} dismissed`, ranked.dismissed)}
        </List>
      </>
    )
  }

  return (
    <div className="eval-ui-tab">
      <div className="eval-ui-tab__top">
        {header}
        {banners}
      </div>
      <div className="eval-ui-tab__body">
        {list.length === 0 ? (
          <div className="eval-ui-scroll">{listBody}</div>
        ) : (
        <Split
          narrow={narrow}
          wide
          list={listBody}
          detail={current ? <OpportunityDetail key={current.id} api={api} o={current} nav={nav} onChanged={opps.reload} fixes={fixById} config={cfg.data?.config} /> : null}
          placeholder={
            <EmptyState
              compact
              title="Pick an opportunity"
              description="Start with the biggest one that is not tried yet. You get the evidence from real runs and a button that asks Claude Code to fix it. eval then proves the fix with the E2E before and after, and opens a draft pull request only if it improved. A campaign is one E2E run in CI; a case is one scenario run once inside it."
            />
          }
          detailKey={selected}
          onBack={() => setSelected(null)}
          backLabel="Opportunities"
        />
        )}
      </div>
    </div>
  )
}

/** Why an opportunity leaves the ranked list; the reason stays on it. */
const DISMISS_REASONS = ['Model or provider cause', 'By design', 'Test fixture or noise', 'Not worth fixing'] as const
type DismissReason = (typeof DISMISS_REASONS)[number]

function targetedBusy(t: TargetedScenario | null | undefined): boolean {
  return t?.status === 'writing' || t?.status === 'probing'
}

const TARGETED_STATUS: Record<TargetedScenario['status'], string> = {
  writing: 'Being written',
  probing: 'Running on the control',
  ready: 'Ready: the next fix proves on it',
  unusable: 'Does not provoke the pattern',
  failed: 'Failed',
}

/** A harness-e2e scenario aimed at this opportunity: offered when the CI scenarios can't show the effect. */
function TargetedSection({ api, o, t, rates, onChanged }: { api: EvalApi; o: Opportunity; t: TargetedScenario | null; rates: ScenarioRate[]; onChanged: () => void }) {
  const [notes, setNotes] = useState('')
  const a = useAct()
  if (!t && !wantsTargeted(rates)) return null
  const write = async () => {
    const res = await a.act('write', () => api.writeScenario(o.id, notes.trim() || undefined))
    if (res) {
      setNotes('')
      onChanged()
    }
  }
  const reprobe = async () => {
    if (await a.act('probe', () => api.probeScenario(o.id))) onChanged()
  }
  const probe = probeLine(t?.probe)
  return (
    <Section
      title="Targeted scenario"
      hint="The CI scenarios can't show this effect well. A separate Claude Code session can write a harness-e2e scenario from the evidence alone, run it on the current Harness to check it provokes the pattern, and the next fix then proves its change there. The fixing session reads it but can't change it."
    >
      {a.error ? <ErrorPanel headline="That did not work" message={a.error} /> : null}
      {t ? (
        <Facts
          rows={[
            ['Status', TARGETED_STATUS[t.status] ?? t.status],
            ['Detail', <span className="eval-ui-wrap">{t.detail}</span>],
            ...(t.spec ? [['Scenario', <><code>{t.spec.id}</code>{t.spec.title ? ` · ${t.spec.title}` : ''}</>] as [string, React.ReactNode]] : []),
            ...(t.spec?.purpose ? [['Purpose', <span className="eval-ui-wrap">{t.spec.purpose}</span>] as [string, React.ReactNode]] : []),
            ...(t.sha256 ? [['Hash', <code>{t.sha256.slice(0, 19)}…</code>] as [string, React.ReactNode]] : []),
            ...(t.probe ? [['Probe', <>{t.probe.url ? <ExtLink href={t.probe.url}>Run on GitHub</ExtLink> : <code>{t.probe.request}</code>} {probe ?? t.probe.status}</>] as [string, React.ReactNode]] : []),
            ...(t.summary ? [['Why it provokes it', <span className="eval-ui-wrap">{firstParagraph(t.summary)}</span>] as [string, React.ReactNode]] : []),
          ]}
        />
      ) : null}
      {targetedBusy(t) ? null : (
        <>
          <label className="eval-ui-label" htmlFor={`spec-notes-${o.id}`}>Notes for the scenario author (optional)</label>
          <ShadcnTextarea
            id={`spec-notes-${o.id}`}
            rows={2}
            value={notes}
            placeholder="What the scenario should do, what it got wrong last time…"
            onChange={(e) => setNotes(e.target.value)}
          />
          <div className="eval-ui-actions">
            {t?.status === 'failed' && t.spec ? (
              <Button variant="primary" onClick={reprobe} disabled={a.busy !== null || o.status === 'dismissed'}>
                {a.busy === 'probe' ? 'Starting…' : 'Probe it again'}
              </Button>
            ) : null}
            <Button variant={t?.status === 'ready' || (t?.status === 'failed' && t.spec) ? 'secondary' : 'primary'} onClick={write} disabled={a.busy !== null || o.status === 'dismissed'}>
              {a.busy === 'write' ? 'Starting…' : t ? 'Write it again' : 'Write a targeted scenario'}
            </Button>
          </div>
        </>
      )}
    </Section>
  )
}

/** "≈ $1.34 Claude Code + $1.46 proof · 10–30 min · draft PR only if it improves · never merges". */
function fixLine(config: Config | undefined, fixes: Fix[]): string {
  const c = typicalCost(fixes)
  const cost = [c.claude !== null ? `${fmtUsd(c.claude)} Claude Code (your plan)` : null, c.proof !== null ? `${fmtUsd(c.proof)} proof` : null].filter(Boolean)
  const pr = config?.pull_request.enabled === false ? 'pull requests are off in Settings' : `${config?.pull_request.draft === false ? 'a' : 'a draft'} PR only if it improves`
  return [cost.length ? `≈ ${cost.join(' + ')}` : null, '10–30 min', pr, 'never merges'].filter(Boolean).join(' · ')
}

/** "≈290k", or "≈12 failures" when the total is not in tokens. */
function totalShort(o: Pick<Opportunity, 'total'>): string {
  return o.total ? `≈${fmtNum(o.total.value)}${o.total.unit === 'tokens' ? '' : ` ${o.total.unit}`}` : '—'
}

function OpportunityDetail({ api, o, nav, onChanged, fixes, config }: { api: EvalApi; o: Opportunity; nav: Nav; onChanged: () => void; fixes: Record<string, Fix>; config?: Config }) {
  const [notes, setNotes] = useState('')
  const [scenarios, setScenarios] = useState('')
  const [why, setWhy] = useState<DismissReason>(DISMISS_REASONS[0])
  const a = useAct()
  // the per-scenario rates and the targeted scenario come with the single
  // opportunity only; poll while a scenario is being written or probed
  const one = useLoad(() => api.opportunity(o.id), [o.id], (d) => (targetedBusy(d?.opportunity.targeted) ? 15_000 : false))
  const rates = one.data?.opportunity.scenario_rates ?? []

  const fix = async () => {
    const named = splitList(scenarios)
    const res = await a.act('fix', () => api.startFix({ opportunity_id: o.id, ...(notes.trim() ? { notes: notes.trim() } : {}), ...(named.length ? { scenarios: named } : {}) }))
    if (res) {
      onChanged()
      nav.openFix(res.fix.id)
    }
  }
  const toggle = async () => {
    const res = await a.act('toggle', () => (o.status === 'dismissed' ? api.restore(o.id) : api.dismiss(o.id, why)))
    if (res) onChanged()
  }

  return (
    <article className="eval-ui-detail">
      <div className="eval-ui-chips">
        <Chip>{GROUP_LABEL[o.group]}</Chip>
        <OppChip status={o.status} />
      </div>
      <h2 className="eval-ui-title">{humanTitle(o.title)}</h2>
      <p className="eval-ui-sig eval-ui-sig--wrap">{o.key}</p>
      <div className="eval-ui-tiles">
        <div className="eval-ui-tile"><span className="eval-ui-hint">Cases</span><strong>{o.metric.cases_affected} / {o.metric.cases_total}</strong><span className="eval-ui-hint">{fmtShare(o.metric.cases_affected, o.metric.cases_total)} of the window</span></div>
        <div className="eval-ui-tile"><span className="eval-ui-hint">Scenarios</span><strong>{o.scenarios.length}</strong><span className="eval-ui-hint">where it shows</span></div>
        <div className="eval-ui-tile"><span className="eval-ui-hint">Total</span><strong>{totalShort(o)}</strong><span className="eval-ui-hint">estimate</span></div>
      </div>
      <p className="eval-ui-hint eval-ui-wrap">{o.detail}</p>
      {o.caveat ? <StatusPanel variant="info" headline="This may not be a Harness problem" detail={<span className="eval-ui-wrap">{o.caveat}</span>} /> : null}

      {a.error ? <ErrorPanel headline="That did not work" message={a.error} /> : null}

      {o.status === 'dismissed' ? (
        <StatusPanel
          variant="info"
          headline="Dismissed"
          detail={o.dismissed_reason ?? 'This opportunity is hidden from the active list.'}
          action={<Button variant="secondary" size="sm" onClick={toggle} disabled={a.busy !== null}>Restore</Button>}
        />
      ) : null}

      <Section title="Fix with Claude Code">
        <div className="eval-ui-actions">
          <Button variant="primary" onClick={fix} disabled={a.busy !== null || o.status === 'dismissed' || o.status === 'fixing'}>
            {a.busy === 'fix' ? 'Starting…' : 'Fix with Claude Code'}
          </Button>
          {o.status === 'dismissed' ? null : (
            <span className="eval-ui-retry">
              <span className="eval-ui-hint">Not worth fixing?</span>
              <Select<DismissReason>
                aria-label="Dismiss because"
                value={why}
                options={DISMISS_REASONS.map((r) => ({ value: r, label: r }))}
                onChange={setWhy}
              />
              <Button variant="secondary" onClick={toggle} disabled={a.busy !== null}>Dismiss</Button>
            </span>
          )}
        </div>
        <p className="eval-ui-hint">{fixLine(config, Object.values(fixes))}</p>
        {o.status === 'fixing' ? <p className="eval-ui-hint">A fix is already running for this opportunity.</p> : null}
        {o.fix_ids.length ? (
          <p className="eval-ui-hint">
            Earlier fixes:{' '}
            {o.fix_ids.map((id) => (
              <Button key={id} variant="ghost" size="sm" onClick={() => nav.openFix(id)}><code>{id}</code></Button>
            ))}
          </p>
        ) : null}
        <details className="eval-ui-details">
          <summary>What happens, and notes or scenarios for this fix</summary>
          <ol className="eval-ui-howto">
            <li>Claude Code reads this opportunity and its evidence and works in its own worktree of <code>origin/main</code>, never your checkout, for up to {config?.fix.max_minutes ?? 60} minutes. It can't push or browse the web, and it ends with one commit or with why nothing should change.</li>
            <li>eval pushes the branch <code>eval/&lt;fix id&gt;</code> to {config?.workers_repo ?? 'the workers repository'} and runs the E2E twice in {config?.e2e_repo ?? 'the E2E repository'}, before and after the change, {config ? `${config.proof.repetitions} repetitions on up to ${config.proof.max_scenarios} scenarios` : 'on the same scenarios'}, both sides at once: usually 10 to 30 minutes.</li>
            <li>{config?.pull_request.enabled === false ? 'You get the verdict; pull requests are off in Settings.' : `If the metric drops and nothing gets worse, eval opens a ${config?.pull_request.draft === false ? '' : 'draft '}pull request with the proof. It never merges.`} You can close the console meanwhile.</li>
          </ol>
          <label className="eval-ui-label" htmlFor={`notes-${o.id}`}>Notes for Claude Code (optional)</label>
          <ShadcnTextarea
            id={`notes-${o.id}`}
            rows={3}
            value={notes}
            placeholder="Where to look, what to avoid, constraints…"
            onChange={(e) => setNotes(e.target.value)}
          />
          <ScenarioField
            id={`scenarios-${o.id}`}
            value={scenarios}
            onChange={setScenarios}
            rates={rates}
            max={config?.proof.max_scenarios}
            placeholder=""
            empty="the choice to Claude Code, or else where the pattern is most frequent"
          />
        </details>
      </Section>

      {o.fix_ids.some((id) => fixes[id]?.claude.summary) ? (
        <Section title="What earlier fixes found" hint="Claude Code's own reading of the cause, first paragraph. Open the fix for the rest and for its proof.">
          <ul className="eval-ui-evidence">
            {[...o.fix_ids].reverse().filter((id) => fixes[id]?.claude.summary).map((id) => {
              const f = fixes[id]
              return (
                <li key={id} className="eval-ui-evidence__item">
                  <div className="eval-ui-evidence__head">
                    <Button variant="ghost" size="sm" onClick={() => nav.openFix(id)}><code>{id}</code></Button>
                    <span className="eval-ui-hint">{f.commits.length ? `${f.commits.length} commit${f.commits.length === 1 ? '' : 's'}${f.verdict ? ` · ${f.verdict.replace('_', ' ')}` : ''}` : 'no change made'}</span>
                  </div>
                  <p className="eval-ui-prose eval-ui-wrap">{firstParagraph(f.claude.summary ?? '')}</p>
                </li>
              )
            })}
          </ul>
        </Section>
      ) : null}

      <Section title={`Evidence (${o.evidence.length})`} hint="Real cases where this was seen. The estimate above is built from them.">
        {o.evidence.length === 0 ? (
          <p className="eval-ui-hint">No evidence was kept for this opportunity.</p>
        ) : (
          <ul className="eval-ui-evidence">
            {o.evidence.map((e) => (
              <li key={`${e.case_key}:${e.entry_id ?? ''}`} className="eval-ui-evidence__item">
                <div className="eval-ui-evidence__head">
                  <code>{e.scenario_id}</code>
                  {e.entry_id ? <span className="eval-ui-hint">entry <code>{e.entry_id}</code></span> : null}
                </div>
                <pre className="eval-ui-excerpt">{e.excerpt}</pre>
                <div className="eval-ui-actions">
                  <ExtLink href={e.run_url}>Open run on GitHub</ExtLink>
                  <Button variant="ghost" size="sm" onClick={() => nav.openCase(e.case_key)}>View case metrics</Button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </Section>

      <Facts
        rows={[
          ['Metric to lower', <><code>{o.metric.name}</code></>],
          ['Average', `${fmtFixed(o.metric.per_case, 2)} ${o.metric.unit}, over all ${o.metric.cases_total} cases of the window`],
          ['Cases affected', `${o.metric.cases_affected} of ${o.metric.cases_total} (${fmtShare(o.metric.cases_affected, o.metric.cases_total)})`],
          ...(totalLabel(o) ? [['Estimated total', <>{totalLabel(o)} <Chip>Estimate</Chip></>] as [string, React.ReactNode]] : []),
          ['Estimated impact', <>{impactLabel(o.impact)} <Chip>Estimate</Chip> <span className="eval-ui-hint">{o.impact.note}</span></>],
          ['Scenarios', o.scenarios.length ? <span className="eval-ui-mono-list">{o.scenarios.map((s) => <code key={s}>{s}</code>)}</span> : 'unknown'],
          ['First seen', fmtDateTime(o.first_seen)],
          ['Last seen', fmtDateTime(o.last_seen)],
        ]}
      />

      <TargetedSection api={api} o={o} t={one.data?.opportunity.targeted ?? null} rates={rates} onChanged={one.reload} />

    </article>
  )
}
