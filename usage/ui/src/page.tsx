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
import { Fragment, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { DayChart } from './chart'
import { type Choice, DAYS, type Days, readChoice, saveChoice } from './choice'
import {
  amount,
  atLeast,
  type By,
  chart,
  costOf,
  type Models,
  period,
  type Report,
  rows,
  shown,
  takes,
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
  const [report, setReport] = useState<Report | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const { confirm, dialog } = useConfirm()
  const { view, days } = choice

  const choose = (next: Partial<Choice>) => {
    const chosen = { ...choice, ...next }
    setChoice(chosen)
    saveChoice(chosen)
  }

  // Only the answer to the last question is shown.
  const asked = useRef(0)
  const load = useCallback(async () => {
    const mine = ++asked.current
    setLoading(true)
    try {
      const answer = await host.iii.call('usage::report', { ...period(days, Date.now()), by_day: true })
      if (mine !== asked.current) return
      setReport(answer as Report)
      setError(null)
    } catch (why) {
      if (mine === asked.current) setError(errorMessage(why))
    } finally {
      if (mine === asked.current) setLoading(false)
    }
  }, [host, days])
  useEffect(() => {
    void load()
    return () => {
      asked.current++
    }
  }, [load])

  const throwAway = async (counted: Report) => {
    const sure = await confirm({
      title: 'Throw away counted calls?',
      description: `This throws away ${takes(counted)}. It can't be undone. The tokens and the cost stay: they are the harness's.`,
      confirmLabel: 'Throw away',
      tone: 'danger',
    })
    if (!sure) return
    try {
      await host.iii.call('usage::forget', { from: counted.from, to: counted.to })
    } catch (why) {
      setError(errorMessage(why))
      return
    }
    await load()
  }

  return (
    <PageShell>
      <PageHeader
        icon={<ChartColumn />}
        title="Usage"
        description="What was used on this engine"
        actions={
          <IconButton label="Refresh" variant="ghost" disabled={loading} onClick={() => void load()}>
            <RefreshCw className={loading ? uiClasses.spin : undefined} />
          </IconButton>
        }
        onClose={onRequestClose}
      />
      <PageBody side={panelSide}>
        <PageMain className="usage-ui-main">
          <div className="usage-ui-content">
            <div className="usage-ui-choices">
              <SegmentedControl
                aria-label="What to look at"
                value={view}
                options={VIEWS}
                onChange={(next) => choose({ view: next })}
              />
              <SegmentedControl
                aria-label="Period"
                variant="radio"
                value={String(days)}
                options={DAYS.map((count) => ({ value: String(count), label: `${count} days` }))}
                onChange={(next) => choose({ days: Number(next) as Days })}
              />
            </div>
            {error ? (
              <StatusPanel
                variant="alert"
                headline="The numbers could not be read"
                detail={shown(error)}
                action={
                  <Button size="sm" variant="secondary" onClick={() => void load()}>
                    Try again
                  </Button>
                }
              />
            ) : null}
            {report ? (
              <div className="usage-ui-report" aria-busy={loading}>
                {view === 'calls' ? (
                  <CallsView report={report} onThrowAway={() => void throwAway(report)} />
                ) : (
                  <ModelsView report={report} view={view} />
                )}
                <p className="usage-ui-note">
                  Days are UTC. ≥ means at least: something of that time was not counted or not reported.
                </p>
              </div>
            ) : loading ? (
              <Skeleton className="usage-ui-waiting" />
            ) : null}
          </div>
        </PageMain>
      </PageBody>
      {dialog}
    </PageShell>
  )
}

function ModelsView({ report, view }: { report: Report; view: 'cost' | 'tokens' }) {
  const [by, setBy] = useState<By>('model')
  const { models } = report
  if (!models) {
    return (
      <EmptyState
        icon={ChartColumn}
        title="No tokens and no cost here"
        description={report.models_missing ?? 'The harness did not say why.'}
      />
    )
  }
  const drawn = chart(report, view)
  const table = rows(models, drawn ? by : by === 'day' ? 'model' : by, view)
  return (
    <>
      <Totals models={models} view={view} />
      {drawn ? (
        <DayChart chart={drawn} view={view} />
      ) : (
        <StatusPanel headline="Numbers by day need a newer harness worker" detail="The totals and the table work without." />
      )}
      <section className="usage-ui-section">
        <SegmentedControl
          aria-label="Table by"
          value={by}
          options={drawn ? BY : BY.filter((option) => option.value !== 'day')}
          onChange={setBy}
        />
        <TableViewport>
          <Table density="compact" className="usage-ui-table">
            <TableHeader>
              <TableRow>
                <TableHead>{BY.find((option) => option.value === by)?.label}</TableHead>
                <TableHead className="usage-ui-number">Cost</TableHead>
                <TableHead className="usage-ui-number">Tokens</TableHead>
                <TableHead className="usage-ui-number">Turns</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {table.map((row) => (
                <TableRow key={row.name}>
                  <TableCell className="usage-ui-name">{shown(row.name)}</TableCell>
                  <TableCell className="usage-ui-number">{costOf(row)}</TableCell>
                  <TableCell className="usage-ui-number">{atLeast(row.tokens, 'tokens', row.complete)}</TableCell>
                  <TableCell className="usage-ui-number">{amount(row.turns, 'calls')}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableViewport>
        {table.length === 0 ? <p className="usage-ui-note">No model was used in this time.</p> : null}
      </section>
    </>
  )
}

function Totals({ models, view }: { models: Models; view: 'cost' | 'tokens' }) {
  const parts: [string, number][] = [
    ['Input', models.input_tokens],
    ['Read from cache', models.cache_read_tokens],
    ['Written to cache', models.cache_write_tokens],
    ['Output', models.output_tokens],
  ]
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
        <dl>
          {parts.map(([name, value]) => (
            <div key={name}>
              <dt>{name}</dt>
              <dd>{amount(value, 'tokens')}</dd>
            </div>
          ))}
        </dl>
      )}
    </section>
  )
}

function CallsView({ report, onThrowAway }: { report: Report; onThrowAway: () => void }) {
  const [open, setOpen] = useState<string | null>(null)
  const { calls } = report
  const drawn = chart(report, 'calls')
  const since = calls.days[0]?.day
  if (calls.days.length === 0) {
    return (
      <EmptyState icon={ChartColumn} title="Nothing counted yet" description="Calls are counted from now on, every five minutes." />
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
        <TableViewport>
          <Table density="compact" className="usage-ui-table">
            <TableHeader>
              <TableRow>
                <TableHead>Group</TableHead>
                <TableHead className="usage-ui-number">Calls</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {calls.groups.map(({ group, calls: count }) => {
                const functions = calls.functions.filter((row) => row.function.split('::')[0] === group)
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
                    {expanded && functions.length === 0 ? (
                      <TableRow>
                        <TableCell className="usage-ui-function" colSpan={2}>
                          None of its functions is among the 50 called most.
                        </TableCell>
                      </TableRow>
                    ) : null}
                  </Fragment>
                )
              })}
            </TableBody>
          </Table>
        </TableViewport>
        {calls.groups_left_out > 0 ? (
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
