import { Button, Card, CardBody, CardHeader, EmptyState, Skeleton, StatusDot, Table, TableBody, TableCell, TableFrame, TableHead, TableHeader, TableRow, TableViewport } from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { Check, CircleAlert, ExternalLink, House, TriangleAlert } from 'lucide-react'
import type { ReactNode } from 'react'
import type { EvalApi } from './api'
import {
  ago,
  fmtNum,
  fmtUsd,
  humanTitle,
  isActive,
  metricLabel,
  needsYou,
  progress,
  readingView,
  signedPct,
  slipLine,
  typicalCost,
  weekCounts,
} from './model'
import type { Nav } from './opportunities'
import { ErrorPanel, FixChip, useLoad, VerdictChip } from './shared'
import type { ConfigResponse, Fix } from './types'

const HEALTH: { key: keyof ConfigResponse['health']; label: string; fix: string }[] = [
  { key: 'gh', label: 'GitHub CLI', fix: 'In a terminal on this machine, run gh auth login, then check again.' },
  { key: 'claude', label: 'Claude Code', fix: 'In a terminal on this machine, run claude and sign in with /login, then check again.' },
  { key: 'repo', label: 'Workers checkout', fix: 'Set the checkout path in Settings.' },
]

/** What a person has to act on, newest first: PRs to review, fixes that broke, fixes running, and what to fix next. */
export function HomeTab({ api, narrow, nav, openSettings }: { api: EvalApi; narrow: boolean; nav: Nav; openSettings: () => void }) {
  const cfg = useLoad(api.config, [])
  const fixList = useLoad(api.fixes, [], (d) => (d?.fixes.some(isActive) ? 5000 : false))
  const opps = useLoad(api.opportunities, [])

  if (cfg.loading || fixList.loading || opps.loading) {
    return (
      <div className="eval-ui-scroll eval-ui-skeletons" aria-busy="true">
        {[0, 1, 2].map((i) => <Skeleton key={i} className="eval-ui-skel-row" />)}
      </div>
    )
  }
  const health = cfg.data?.health
  if (health && HEALTH.some((h) => !health[h.key].ok)) {
    return (
      <div className="eval-ui-scroll">
        <section className="eval-ui-setup" aria-labelledby="eval-setup">
          <h2 id="eval-setup" className="eval-ui-title">Set up eval</h2>
          <p className="eval-ui-hint">Once these are ready, eval reads your CI every {cfg.data?.config.ingest.every_minutes ?? 30} minutes and lists what to fix here.</p>
          <ul className="eval-ui-checks">
            {HEALTH.map((h) => {
              const s = health[h.key]
              return (
                <li key={h.key} className="eval-ui-check">
                  <span className={`eval-ui-check__mark eval-ui-check__mark--${s.ok ? 'ok' : 'warn'}`}>
                    {s.ok ? <Check size={16} aria-label="Ready" /> : <CircleAlert size={16} aria-label="Needs setup" />}
                  </span>
                  <span className="eval-ui-check__text">
                    <strong>{h.label}</strong>
                    <span className="eval-ui-hint eval-ui-wrap">{s.ok ? s.detail : `${s.detail}. ${h.fix}`}</span>
                  </span>
                </li>
              )
            })}
          </ul>
          <div className="eval-ui-actions">
            <Button variant="primary" onClick={cfg.reload}>Check again</Button>
            <Button variant="secondary" onClick={openSettings}>Open Settings</Button>
          </div>
        </section>
      </div>
    )
  }

  const fixes = fixList.data?.fixes ?? []
  const list = opps.data?.opportunities ?? []
  const n = needsYou(fixes, list)
  const week = weekCounts(fixes)
  const cost = typicalCost(fixes)
  const ingest = cfg.data?.ingest
  const reading = ingest ? readingView(ingest) : null
  const nothing = !n.review.length && !n.failed.length && !n.running.length && !n.worth.length

  return (
    <div className="eval-ui-scroll">
      {[cfg, fixList, opps].map((l, i) => (l.error && !l.data ? <ErrorPanel key={i} headline="Could not load everything" message={l.error} onRetry={l.reload} /> : null))}
      <div className={`eval-ui-home${narrow ? ' eval-ui-home--narrow' : ''}`}>
        <div className="eval-ui-home__main">
          <h2 className="eval-ui-title">Needs you</h2>
          {nothing ? (
            <EmptyState
              icon={House}
              title="Nothing needs you"
              description={`No pull request to review, nothing failed or running, and no open opportunity left untried. eval reads CI every ${cfg.data?.config.ingest.every_minutes ?? 30} minutes.`}
            />
          ) : null}
          {n.review.length ? (
            <Panel title="Review" count={n.review.length} aside="eval never merges">
              {n.review.map((f) => <ReviewRow key={f.id} fix={f} nav={nav} />)}
            </Panel>
          ) : null}
          {n.failed.length ? (
            <Panel title="Failed or cancelled" count={n.failed.length}>
              {n.failed.map((f) => (
                <Row key={f.id} chip={<FixChip status={f.status} />} title={humanTitle(f.objective)} onOpen={() => nav.openFix(f.id)} meta={f.error?.message ?? f.stage_detail}>
                  <Button variant="secondary" size="sm" onClick={() => nav.openFix(f.id)}>Open to retry</Button>
                </Row>
              ))}
            </Panel>
          ) : null}
          {n.running.length ? (
            <Panel title="Running" count={n.running.length}>
              {n.running.map((f) => {
                const p = progress(f)
                return (
                  <Row key={f.id} chip={<FixChip status={f.status} />} title={humanTitle(f.objective)} onOpen={() => nav.openFix(f.id)} meta={`${p.step ? `${p.step} · ` : ''}${f.stage_detail} · started ${ago(formatRelative(f.created_at))}`}>
                    <span className="eval-ui-bar" role="progressbar" aria-label="Steps done" aria-valuemin={0} aria-valuemax={p.total} aria-valuenow={p.done}>
                      <span style={{ width: `${(p.done / p.total) * 100}%` }} />
                    </span>
                  </Row>
                )
              })}
            </Panel>
          ) : null}
          {n.worth.length ? (
            <Panel
              title="Worth fixing now"
              aside={cost.claude !== null && cost.proof !== null ? `a fix ≈ ${fmtUsd(cost.claude)} Claude Code + ${fmtUsd(cost.proof)} proof` : undefined}
            >
              <TableViewport>
                <TableFrame>
                  <Table density="compact" aria-label="Worth fixing now">
                    <TableHeader>
                      <TableRow>
                        <TableHead>Opportunity</TableHead>
                        <TableHead className="eval-ui-right">Cases</TableHead>
                        {narrow ? null : <TableHead className="eval-ui-right">Scenarios</TableHead>}
                        <TableHead className="eval-ui-right">Total</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {n.worth.map((o) => (
                        <TableRow key={o.id} interactive onClick={() => nav.openOpportunity(o.id)}>
                          <TableCell>
                            <Button variant="ghost" size="sm" className="eval-ui-textlink eval-ui-rowtitle" onClick={(e) => { e.stopPropagation(); nav.openOpportunity(o.id) }}>{humanTitle(o.title)}</Button>
                          </TableCell>
                          <TableCell className="eval-ui-num eval-ui-right">{o.metric.cases_affected} / {o.metric.cases_total}</TableCell>
                          {narrow ? null : <TableCell className="eval-ui-num eval-ui-right">{o.scenarios.length}</TableCell>}
                          <TableCell className="eval-ui-num eval-ui-right">≈{fmtNum(o.total.value)}{o.total.unit === 'tokens' ? '' : ` ${o.total.unit}`}</TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </TableFrame>
              </TableViewport>
            </Panel>
          ) : null}
        </div>
        <aside className="eval-ui-home__aside">
          <Panel title="Last 7 days">
            <dl className="eval-ui-counts">
              <dt>Fixes</dt><dd>{week.fixes}</dd>
              <dt>Improved</dt><dd>{week.improved}</dd>
              <dt>No change</dt><dd>{week.no_change}</dd>
              <dt>Inconclusive</dt><dd>{week.inconclusive}</dd>
              {week.regression ? <><dt>Regression</dt><dd>{week.regression}</dd></> : null}
            </dl>
          </Panel>
          {ingest ? (
            <Panel title="Reading CI">
              <p className="eval-ui-status">
                <StatusDot tone={reading!.tone} pulse={ingest.state === 'reading'} aria-hidden />
                <span className="eval-ui-wrap">{reading!.text}</span>
              </p>
              <p className="eval-ui-hint">{fmtNum(ingest.runs)} campaigns · {fmtNum(ingest.cases)} cases stored</p>
            </Panel>
          ) : null}
        </aside>
      </div>
    </div>
  )
}

function Panel({ title, count, aside, children }: { title: string; count?: number; aside?: string; children: ReactNode }) {
  return (
    <Card className="eval-ui-panel">
      <CardHeader className="eval-ui-panel__head">
        <h3 className="eval-ui-panel__title">{title}</h3>
        {count !== undefined ? <span className="eval-ui-count">{count}</span> : null}
        {aside ? <span className="eval-ui-hint eval-ui-panel__aside">{aside}</span> : null}
      </CardHeader>
      <CardBody className="eval-ui-panel__body">{children}</CardBody>
    </Card>
  )
}

function Row({ chip, title, meta, onOpen, children }: { chip: ReactNode; title: string; meta: ReactNode; onOpen: () => void; children?: ReactNode }) {
  return (
    <div className="eval-ui-need">
      <span className="eval-ui-need__chip">{chip}</span>
      <span className="eval-ui-need__text">
        <Button variant="ghost" size="sm" className="eval-ui-textlink eval-ui-rowtitle" onClick={onOpen}>{title}</Button>
        <span className="eval-ui-hint eval-ui-wrap">{meta}</span>
      </span>
      {children ? <span className="eval-ui-need__act">{children}</span> : null}
    </div>
  )
}

function ReviewRow({ fix, nav }: { fix: Fix; nav: Nav }) {
  const c = fix.proof?.comparison
  const slip = slipLine(fix)
  const pr = fix.pull_request!
  return (
    <Row
      chip={fix.verdict ? <VerdictChip verdict={fix.verdict} /> : <FixChip status={fix.status} />}
      title={humanTitle(fix.objective)}
      onOpen={() => nav.openFix(fix.id)}
      meta={
        <>
          {c && c.delta_pct !== null ? <><strong className="eval-ui-num">{signedPct(c.delta_pct)}</strong> {metricLabel(c.name)}</> : fix.stage_detail}
          {slip ? <span className="eval-ui-slip"><TriangleAlert size={16} aria-label="Warning" /> {slip}</span> : null}
          {fix.verdict === 'improved' ? null : <span> · the PR is open without an improvement: close it or retry</span>}
        </>
      }
    >
      <Button asChild variant={fix.verdict === 'improved' ? 'primary' : 'secondary'} size="sm">
        <a href={pr.url} target="_blank" rel="noopener noreferrer">Review PR #{pr.number}<ExternalLink size={16} aria-hidden /></a>
      </Button>
    </Row>
  )
}

