import {
  Button,
  EmptyState,
  type Host,
  IconButton,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  SegmentedControl,
  Skeleton,
  StatusPanel,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Activity, Bot, Box, Calendar, ChartColumn, ChevronRight, DollarSign, Hash, RefreshCw } from '@iii-workers/icons'
import { Fragment, type ReactNode, useCallback, useEffect, useState } from 'react'
import { DayChart, tone } from './chart'
import { Where } from './everywhere'
import { ExportDialog } from './export'
import { type Choice, DAYS, type Days, readChoice, saveChoice } from './choice'
import { PlanLimits } from './limits-section'
import { ModelDialog } from './model'
import { agentName, modelName } from './names'
import { ShareBar } from './share-bar'
import { type Everywhere, type Source, sourceOf, told } from './source'
import {
  agentOf,
  amount,
  atLeast,
  bandsOf,
  type By,
  chart,
  kinds,
  type Models,
  OTHER,
  only,
  outOf,
  percent,
  period,
  type Report,
  rows,
  shown,
  type Spent,
  takes,
  toggled,
  tokens,
  type View,
} from './usage'

const VIEWS: { value: View; label: string; icon: ReactNode }[] = [
  { value: 'cost', label: 'Cost', icon: <DollarSign /> },
  { value: 'tokens', label: 'Tokens', icon: <Hash /> },
  { value: 'calls', label: 'Calls', icon: <Activity /> },
]
const BY: { value: By; label: string; icon: ReactNode }[] = [
  { value: 'model', label: 'Model', icon: <Box /> },
  { value: 'agent', label: 'Agent', icon: <Bot /> },
  { value: 'day', label: 'Day', icon: <Calendar /> },
]

export function UsagePage({ host, panelSide = 'left', onRequestClose }: { host: Host } & Partial<PageRenderProps>) {
  const [choice, setChoice] = useState<Choice>(readChoice)
  const [answer, setAnswer] = useState<{ asked: string; report?: Report; everywhere?: Everywhere & Spent } | null>(null)
  // The workers that know what was used outside iii; null until that is known.
  const [sources, setSources] = useState<string[] | null>(null)
  const [lost, setLost] = useState(false)
  const [failure, setFailure] = useState<{ headline: string; detail: string } | null>(null)
  const [loading, setLoading] = useState(true)
  const [round, setRound] = useState(0)
  const [exporting, setExporting] = useState(false)
  /** The agents that are left out, in every period. */
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set())
  const { confirm, dialog } = useConfirm()
  const { days } = choice
  const outside = choice.where === 'everywhere' && sources?.length !== 0
  // Calls are iii's own.
  const view = outside && choice.view === 'calls' ? 'cost' : choice.view
  const source = sourceOf(sources ?? [], choice.source)
  // Numbers of another period or place are never shown under this one.
  const asked = `${days} ${outside ? (source ?? '') : 'in iii'}`
  const { report, everywhere } = answer?.asked === asked ? answer : {}
  const waiting = outside && sources === null
  const toPick = outside && !waiting && source === null
  const worker = outside ? source : null

  const choose = (next: Partial<Choice>) => {
    const chosen = { ...choice, ...next }
    setChoice(chosen)
    saveChoice(chosen)
  }

  const ask = useCallback(
    async (count: Days) =>
      (await host.iii.call('usage::report', { ...period(count, Date.now()), by_day: true })) as Report,
    [host],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new `round` asks again.
  useEffect(() => {
    let gone = false
    host.iii
      .call('usage::everywhere', { only_sources: true })
      .then((next) => {
        if (gone) return
        setSources((next as Everywhere).sources)
        setLost(false)
      })
      .catch(() => {
        if (gone) return
        // Those that were known stay. Without any the page has what was used in iii.
        setSources((known) => known ?? [])
        setLost(true)
      })
    return () => {
      gone = true
    }
  }, [host, round])

  const askEverywhere = useCallback(
    async (count: Days, worker: string) => {
      const window = period(count, Date.now())
      return { ...window, ...((await host.iii.call('usage::everywhere', { ...window, source: worker })) as Everywhere) }
    },
    [host],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new `round` asks again.
  useEffect(() => {
    if (waiting || toPick) {
      setLoading(waiting)
      setFailure(null)
      return
    }
    let gone = false
    setLoading(true)
    const answers =
      worker !== null
        ? askEverywhere(days, worker).then((next) => ({ asked, everywhere: next }))
        : ask(days).then((next) => ({ asked, report: next }))
    answers
      .then((next) => {
        if (gone) return
        setAnswer(next)
        setFailure(null)
      })
      .catch((why) => {
        if (!gone) setFailure({ headline: 'The numbers could not be read', detail: errorMessage(why) })
      })
      .finally(() => {
        if (!gone) setLoading(false)
      })
    return () => {
      gone = true
    }
  }, [ask, askEverywhere, asked, days, round, toPick, waiting, worker])
  const reload = () => setRound((last) => last + 1)

  const throwAway = async () => {
    let failed = 'The calls could not be counted, so nothing was thrown away'
    try {
      // The numbers on the page may be hours old: the question has today's.
      const counted = await ask(days)
      const sure = await confirm({
        title: 'Throw away counted calls?',
        description: `This throws away ${takes(counted)}, and what is called until you confirm. It can't be undone. The tokens and the cost stay: they are the harness's.`,
        confirmLabel: 'Throw away',
        tone: 'danger',
      })
      if (!sure) return
      failed = 'Not all of these calls could be thrown away'
      await host.iii.call('usage::forget', { from: counted.from, to: counted.to })
    } catch (why) {
      setFailure({ headline: failed, detail: errorMessage(why) })
      return
    }
    reload()
  }

  return (
    <PageShell>
      <PageHeader
        icon={<ChartColumn />}
        title="Usage"
        description={outside ? 'What was used in iii and outside it' : 'What was used on this engine'}
        actions={
          <IconButton label="Refresh" variant="ghost" disabled={loading} onClick={reload}>
            <RefreshCw className={loading ? uiClasses.spin : undefined} />
          </IconButton>
        }
        onClose={onRequestClose}
      />
      <PageBody side={panelSide}>
        <PageMain className="usage-ui-main">
          <div className="usage-ui-content">
            <PlanLimits host={host} />
            {sources && sources.length > 0 ? (
              <div className="usage-ui-choices">
                <Where choice={choice} sources={sources} onChange={choose} />
              </div>
            ) : null}
            {lost && choice.where === 'everywhere' ? (
              <p className="usage-ui-note" role="status">
                Which workers know what was used outside iii could not be read just now. Refresh to try again.
              </p>
            ) : null}
            <div className="usage-ui-choices">
              <SegmentedControl
                aria-label="What to look at"
                value={view}
                options={outside ? VIEWS.filter((option) => option.value !== 'calls') : VIEWS}
                onChange={(next) => choose({ view: next })}
              />
              <SegmentedControl
                aria-label="Period"
                variant="radio"
                value={String(days)}
                options={DAYS.map((count) => ({ value: String(count), label: count > 300 ? '12 months' : `${count} days` }))}
                onChange={(next) => choose({ days: Number(next) as Days })}
              />
            </div>
            {failure ? (
              <StatusPanel
                variant="alert"
                headline={failure.headline}
                detail={shown(failure.detail)}
                action={
                  <Button size="sm" variant="secondary" onClick={reload}>
                    Read the numbers again
                  </Button>
                }
              />
            ) : null}
            {toPick ? (
              <EmptyState
                icon={ChartColumn}
                title="Whose numbers?"
                description="Several workers know what was used outside iii. Pick one above: they may have counted the same work."
              />
            ) : null}
            {report || everywhere ? (
              <div className="usage-ui-report" aria-busy={loading}>
                {report && view === 'calls' ? (
                  <CallsView report={report} onThrowAway={() => void throwAway()} />
                ) : null}
                {report && view !== 'calls' ? (
                  <ModelsView
                    report={report}
                    view={view}
                    hidden={hidden}
                    onHide={setHidden}
                    onExport={() => setExporting(true)}
                  />
                ) : null}
                {everywhere && view !== 'calls' ? (
                  <ModelsView
                    key="everywhere"
                    report={everywhere}
                    view={view}
                    source={everywhere.source}
                    hidden={hidden}
                    onHide={setHidden}
                  />
                ) : null}
                <p className="usage-ui-note">
                  Days are UTC. ≥ and a striped bar mean at least: something of that time was not counted or not
                  reported. A dotted line is a {days > 300 ? 'week' : 'day'} nobody counted.
                </p>
              </div>
            ) : loading ? (
              <Skeleton className="usage-ui-waiting" />
            ) : null}
          </div>
        </PageMain>
      </PageBody>
      {dialog}
      {exporting ? <ExportDialog host={host} onClose={() => setExporting(false)} /> : null}
    </PageShell>
  )
}

function ModelsView({
  report,
  view,
  source,
  hidden,
  onHide,
  onExport,
}: {
  report: Spent
  view: 'cost' | 'tokens'
  /** The worker that knows what was used outside iii too. It doesn't know turns. */
  source?: Source | null
  hidden: ReadonlySet<string>
  onHide: (names: ReadonlySet<string>) => void
  onExport?: () => void
}) {
  const [chosen, setChosen] = useState<By>('model')
  const [open, setOpen] = useState<string | null>(null)
  if (!report.models) {
    return (
      <EmptyState
        icon={ChartColumn}
        title="No tokens and no cost here"
        description={report.models_missing ?? 'The harness did not say why.'}
      />
    )
  }
  const all = report.models
  const bands = bandsOf(all)
  const agents = [...new Set(all.by_model.map((used) => agentOf(used.model)))]
  const out = outOf(bands, agents, hidden)
  // This period may not have an agent that was left out in another one.
  const gone = agents.filter((agent) => hidden.has(agent))
  const models = gone.length > 0 ? only(all, (model) => !hidden.has(agentOf(model))) : all
  const drawn = chart({ ...report, models }, view, bands)
  const toggle = (name: string) => onHide(toggled(bands, agents, hidden, name))
  const by = chosen === 'day' && !drawn ? 'model' : chosen
  const table = rows(models, by, view)
  const measure = (row: { cost: number; tokens: number }) => (view === 'cost' ? row.cost : row.tokens)
  const total = table.reduce((sum, row) => sum + measure(row), 0)
  const share = (row: { cost: number; tokens: number }) => (total > 0 ? measure(row) / total : 0)
  const inIii = (name: string) => source && !source.providers.includes(agentOf(name))
  const left = gone.filter((agent) => !out.has(OTHER) || bands.of(agent) !== OTHER)
  const without = [...left.map((agent) => agentName(agent, agents)), ...(out.has(OTHER) ? ['the others'] : [])]
  return (
    <>
      <Totals models={models} view={view} />
      {source ? <p className="usage-ui-note">{told(source, report.from).join(' ')}</p> : null}
      {without.length > 0 ? <p className="usage-ui-note">Without {without.join(', ')}.</p> : null}
      {drawn ? (
        <DayChart
          chart={drawn}
          view={view}
          hidden={out}
          onToggle={bands.names.length > 1 || out.size > 0 ? toggle : undefined}
        />
      ) : (
        <StatusPanel headline="Numbers by day need a newer harness worker" detail="The totals and the table work without." />
      )}
      <section className="usage-ui-section">
        <SegmentedControl
          aria-label="Table by"
          value={by}
          options={drawn ? BY : BY.filter((option) => option.value !== 'day')}
          onChange={setChosen}
        />
        <TableViewport>
          <Table density="compact" className="usage-ui-table">
            <TableHeader>
              <TableRow>
                <TableHead>{BY.find((option) => option.value === by)?.label}</TableHead>
                <TableHead className="usage-ui-number">Cost</TableHead>
                <TableHead className="usage-ui-number">Tokens</TableHead>
                {by === 'day' ? null : <TableHead className="usage-ui-number usage-ui-share">Share</TableHead>}
                {source ? null : <TableHead className="usage-ui-number">Turns</TableHead>}
              </TableRow>
            </TableHeader>
            <TableBody>
              {table.map((row) => (
                <TableRow key={row.name}>
                  <TableCell className="usage-ui-name">
                    {by === 'model' ? (
                      <button type="button" className="usage-ui-group" onClick={() => setOpen(row.name)}>
                        {modelName(row.name, agents)}
                      </button>
                    ) : by === 'agent' ? (
                      agentName(row.name, agents)
                    ) : (
                      row.name
                    )}
                    {by !== 'day' && inIii(row.name) ? <span className="usage-ui-note"> only in iii</span> : null}
                    {by !== 'day' && measure(row) > 0 ? (
                      <div className="usage-ui-part" aria-hidden>
                        <i
                          data-tone={tone(bands.of(agentOf(row.name)), bands.names)}
                          style={{ width: `${share(row) * 100}%` }}
                        />
                      </div>
                    ) : null}
                  </TableCell>
                  <TableCell className="usage-ui-number">{atLeast(row.cost, 'cost', row.complete)}</TableCell>
                  <TableCell className="usage-ui-number">{atLeast(row.tokens, 'tokens', row.complete)}</TableCell>
                  {by === 'day' ? null : (
                    <TableCell className="usage-ui-number usage-ui-share">
                      {measure(row) > 0 ? percent(share(row)) : null}
                    </TableCell>
                  )}
                  {source ? null : <TableCell className="usage-ui-number">{amount(row.turns, 'calls')}</TableCell>}
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableViewport>
        {table.length === 0 ? (
          <p className="usage-ui-note">
            {gone.length > 0 ? 'All that was used in this time is left out.' : 'No model was used in this time.'}
          </p>
        ) : null}
        {onExport ? (
          <div>
            <Button size="sm" variant="secondary" onClick={onExport}>
              Export for an estimate…
            </Button>
          </div>
        ) : null}
      </section>
      {open ? (
        <ModelDialog
          report={{ ...report, models }}
          model={open}
          name={modelName(open, agents)}
          bands={bands}
          view={view}
          turns={!source}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </>
  )
}

function Totals({ models, view }: { models: Models; view: 'cost' | 'tokens' }) {
  return (
    <section className="usage-ui-totals">
      <strong>
        {view === 'cost'
          ? atLeast(models.cost_usd, 'cost', models.complete)
          : atLeast(tokens(models), 'tokens', models.complete)}
      </strong>
      {view === 'cost' ? (
        <p className="usage-ui-note">At the prices of the providers' APIs. With a subscription you didn't pay this.</p>
      ) : (
        <ShareBar label="Tokens by kind" parts={kinds(models)} />
      )}
    </section>
  )
}

function CallsView({ report, onThrowAway }: { report: Report; onThrowAway: () => void }) {
  const [open, setOpen] = useState<string | null>(null)
  const [by, setBy] = useState<'group' | 'day'>('group')
  const { calls } = report
  const drawn = chart(report, 'calls')
  const since = calls.days[0]?.day
  if (calls.days.length === 0) {
    return (
      <EmptyState icon={ChartColumn} title="No calls counted yet" description="The engine's counts could not be read yet. The worker keeps trying." />
    )
  }
  return (
    <>
      <section className="usage-ui-totals">
        <strong>{atLeast(calls.total, 'calls', calls.complete)}</strong>
        <p className="usage-ui-note">
          Calls of functions, also those that workers make among themselves.
          {since && since > report.from ? ` Counted since ${since}.` : null}
        </p>
      </section>
      {drawn ? <DayChart chart={drawn} view="calls" /> : null}
      <section className="usage-ui-section">
        <SegmentedControl
          aria-label="Table by"
          value={by}
          options={[
            { value: 'group', label: 'Group', icon: <Box /> },
            { value: 'day', label: 'Day', icon: <Calendar /> },
          ]}
          onChange={setBy}
        />
        <TableViewport>
          <Table density="compact" className="usage-ui-table">
            <TableHeader>
              <TableRow>
                <TableHead>{by === 'day' ? 'Day' : 'Group'}</TableHead>
                <TableHead className="usage-ui-number">Calls</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {by === 'day'
                ? [...calls.days].reverse().map((day) => (
                    <TableRow key={day.day}>
                      <TableCell>{day.day}</TableCell>
                      <TableCell className="usage-ui-number">{atLeast(day.calls, 'calls', day.complete)}</TableCell>
                    </TableRow>
                  ))
                : null}
              {(by === 'group' ? calls.groups : []).map(({ group, calls: count }) => {
                const functions = calls.functions.filter((row) => row.function.split('::')[0] === group)
                const others = count - functions.reduce((sum, row) => sum + row.calls, 0)
                const expanded = open === group
                return (
                  <Fragment key={group}>
                    <TableRow>
                      <TableCell className="usage-ui-name">
                        <button
                          type="button"
                          className="usage-ui-group"
                          aria-expanded={expanded}
                          onClick={() => setOpen(expanded ? null : group)}
                        >
                          <ChevronRight aria-hidden />
                          {shown(group)}
                        </button>
                      </TableCell>
                      <TableCell className="usage-ui-number">{atLeast(count, 'calls', calls.complete)}</TableCell>
                    </TableRow>
                    {expanded
                      ? functions.map((row) => (
                          <TableRow key={row.function}>
                            <TableCell className="usage-ui-name usage-ui-function">{shown(row.function)}</TableCell>
                            <TableCell className="usage-ui-number">
                              {atLeast(row.calls, 'calls', calls.complete)}
                            </TableCell>
                          </TableRow>
                        ))
                      : null}
                    {expanded && others > 0 ? (
                      <TableRow>
                        <TableCell className="usage-ui-function">Others of this group, called less</TableCell>
                        <TableCell className="usage-ui-number">{atLeast(others, 'calls', calls.complete)}</TableCell>
                      </TableRow>
                    ) : null}
                  </Fragment>
                )
              })}
            </TableBody>
          </Table>
        </TableViewport>
        {by === 'group' && calls.groups_left_out > 0 ? (
          <p className="usage-ui-note">{calls.groups_left_out} more groups with fewer calls.</p>
        ) : null}
        <div>
          <Button size="sm" variant="secondary" onClick={onThrowAway}>
            Throw away these calls…
          </Button>
        </div>
      </section>
    </>
  )
}
