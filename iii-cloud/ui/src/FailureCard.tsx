import type { Host } from '@iii-dev/console-ui'
import { Button, Chip } from '@iii-dev/console-ui'
import { Braces, FileCode, Terminal } from 'lucide-react'
import { type CSSProperties, type ReactNode, useState } from 'react'
import { AgentBar, AgentControls, type BarMark } from './AgentRow'
import { useCloud } from './api'
import { clock, useLaunch } from './asked'
import { type CheckLine, LineList } from './CheckStage'
import { handOff, openAgentChat } from './handoff'
import {
  activeSameKind,
  agentAsks,
  barParts,
  diagnosed,
  failedStage,
  failureWords,
  minutesLabel,
  missingVariable,
  type Origin,
  sendLabel,
  sha7,
  stageRows,
  usualOf,
  waitsFor,
  wentLiveOf,
  when,
} from './model'
import { Dot, Mono, SectionCard, StatePill } from './parts'
import type { Route } from './route'
import { barScale, StageBar } from './StageBar'
import type { Deploy, DiagnosisEvidence, DiagnosisView, Status, VariableNames } from './types'

/** The failure in one plain sentence: the worker's title, else the stage and what happened there. */
export function failureTitle(d: Deploy): string {
  // A build names the worker it built ("The build of rbac-auth failed"), also on records stored before it did.
  const worker = d.failure?.worker ?? d.error?.worker
  if ((d.failure?.code ?? d.error?.code) === 'BUILD_FAILED' && worker) return `The build of ${worker} failed`
  if (d.failure?.title) return d.failure.title
  return `The deploy failed at ${failedStage(d)}${d.error ? `: ${failureWords(d.error)}` : ''}`
}

/** "Deployment #7 failed: <cause>": the failure's line where the deployment is named first. */
export function failedLine(d: Deploy): string {
  if (d.failure?.title) return `Deployment #${d.number} failed: ${d.failure.title}`
  return `Deployment #${d.number} failed at ${failedStage(d)}${d.error ? `: ${failureWords(d.error)}` : ''}`
}

/** The failing stage's last lines, as the worker kept them. */
export function failureTail(d: Deploy): string[] {
  return d.failure ? d.failure.log_tail : d.log_tail
}

/** "Plan ✓ · Build ✓ · Database and secrets ✕ · Workers not run · Address not run": where the deployment stopped. */
export function stageLine(d: Deploy): string {
  return stageRows(d)
    .map(
      (r) =>
        `${r.short}${r.tone === 'ok' ? ' ✓' : r.tone === 'alert' ? ' ✕' : r.tone === 'live' ? ' running' : ' not run'}`,
    )
    .join(' · ')
}

/** The kept lines from the first one that says what broke: the error itself, not only what came after it. */
export function fromFirstError(lines: string[]): string[] {
  const i = lines.findIndex((l) => /\berror\b|ERR_|fatal|panic/i.test(l))
  return i < 0 ? lines : lines.slice(i)
}

/** Log lines in the shared pre, from the top: they start at the error. */
export function LogLines({ lines }: { lines: string[] }) {
  return <pre className="iii-cloud-log">{lines.join('\n')}</pre>
}

/** Your agent on this failure: its state, what it says or asks, its chat and Stop; null when it is not on it. */
function fixBar(host: Host, status: Status): { mark: BarMark; title: string; sub?: ReactNode; acts: ReactNode } | null {
  const a = status.agent
  if (!a || (a.kind ?? status.handoff_brief?.kind) !== 'deploy_fix') return null
  const acts = (chat: string) => (
    <AgentControls host={host} agent={a} branch={status.project?.workspace?.branch} chat={chat} />
  )
  if (agentAsks(status))
    return {
      mark: 'warn',
      title: 'Your agent is waiting for your answer',
      sub: a.question ?? 'It has a question in its chat.',
      acts: acts('Answer in the chat'),
    }
  switch (a.state) {
    case 'starting':
      return {
        mark: 'ring',
        title: 'Your agent is starting',
        sub: 'Opening its chat with this failure.',
        acts: acts('Open chat'),
      }
    case 'working':
      return {
        mark: 'live',
        title: 'Your agent is fixing this failure',
        sub: `working ${minutesLabel(Date.now() - Date.parse(a.started_at))}, in a separate copy${a.current ? ` · ${a.current}` : ''}`,
        acts: acts('Open chat'),
      }
    case 'waiting':
      return { mark: 'live', title: `Your agent waits${waitsFor(a)}`, acts: acts('Open chat') }
    case 'waiting_for_you':
      return { mark: 'ok', title: "Your agent's part is done", sub: a.question ?? undefined, acts: acts('Open chat') }
    case 'stalled':
      return {
        mark: 'warn',
        title: 'Your agent stopped making progress',
        sub: a.question ?? 'It may be stuck: open its chat, or stop it.',
        acts: acts('Open chat'),
      }
    default:
      return null
  }
}

/** "A push by bruno at 16:10, not checked": who started it, when, and whether it was checked. */
function startedLine(o: Origin, at: string): string {
  const what =
    o.from === 'push' ? `A push${o.by ? ` by ${o.by}` : ''}` : o.origin.charAt(0).toUpperCase() + o.origin.slice(1)
  return `${what} at ${clock(at)}${o.checked ? ' · checked' : ', not checked'}`
}

/** "3 s", "2 min 1 s", "1 min": the legend's times as the board writes them. */
export function lapse(ms: number | null): string {
  if (ms == null) return '–'
  const total = Math.round(ms / 1000)
  const [m, s] = [Math.floor(total / 60), total % 60]
  return m ? `${m} min${s ? ` ${s} s` : ''}` : `${s} s`
}

/** The columns of the stage legend, as wide as the board draws them. */
const LEGEND_WEIGHT: Record<string, number> = { plan: 1, build: 1.6, data: 1.3, workers: 2, routes: 1 }

const seconds = (e: DiagnosisEvidence) =>
  new Date(
    e.locator.kind === 'log' && e.locator.timestamp_ns ? e.locator.timestamp_ns / 1e6 : e.observed_at,
  ).toLocaleTimeString('en-GB', { hour12: false })

/** One step of the evidence chain: its mark, what it is, and what it shows. */
function Evidence({ icon, label, children }: { icon: ReactNode; label: ReactNode; children: ReactNode }) {
  return (
    <li className="iii-cloud-diag-step">
      <span className="iii-cloud-diag-mark">{icon}</span>
      <span className="iii-cloud-diag-what">
        <span className="iii-cloud-diag-label">{label}</span>
        {children}
      </span>
    </li>
  )
}

/**
 * The failure handed to the agent: "Fix with your agent" (or `label`). With `go` (a card elsewhere), it then opens the
 * failed deployment's page, where the agent's bar is; without, the person stays where they are. While the agent is on
 * it, the way into its chat.
 */
export function FixButton({
  host,
  status,
  deploy,
  go,
  label = 'Fix with your agent',
}: {
  host: Host
  status: Status
  deploy: Deploy
  go?: (r: Route) => void
  label?: string
}) {
  const launching = useLaunch()?.kind === 'launching'
  if (activeSameKind(status, 'deploy_fix')) {
    return (
      <Button variant="secondary" onClick={() => openAgentChat(host, status)}>
        Open your agent's chat
      </Button>
    )
  }
  return (
    <Button
      variant="primary"
      disabled={launching || !host.chat?.compose}
      onClick={() => {
        void handOff(host, status, 'deploy_fix', deploy).then((ok) => {
          if (ok) go?.({ at: 'deploy', env: deploy.environment_id, deploy: deploy.id })
        })
      }}
    >
      {sendLabel(status, 'deploy_fix', label)}
    </Button>
  )
}

/**
 * A failed deployment's page: the cause as the title with Failed, what it was and what still serves, "Fix with your
 * agent" (the agent's bar instead while it is on it: the person stays here), then "Where it stopped" as the check's
 * lines, the failed step open with its lines from the first error. On a narrow pane the action is a bar at the bottom.
 */
export function FailureCard({
  host,
  status,
  deploy,
  servingNumber,
  narrow = false,
  go,
  origin,
}: {
  host: Host
  status: Status
  deploy: Deploy
  /** The number of the deployment that still serves, by iii cloud's list; null: nothing does; undefined: not read yet. */
  servingNumber?: number | null
  narrow?: boolean
  go?: (r: Route) => void
  /** Who started it and from where. */
  origin?: Origin
}) {
  const f = deploy.failure
  const hint = f ? f.hint : deploy.error?.hint
  const env = status.project?.environments.find((e) => e.id === deploy.environment_id)?.name ?? 'the environment'
  // From iii cloud's list (the worker keeps only its latest records): until it is read, no line says either way.
  const serving = servingNumber
  const lines = failureTail(deploy)
  const readLines = go ? (
    <button
      type="button"
      className="iii-cloud-linkbtn iii-cloud-small"
      onClick={() => go({ at: 'logs', env: deploy.environment_id, deploy: deploy.id })}
    >
      {`Lines of #${deploy.number} here`}
    </button>
  ) : null
  const diagnosis = useCloud<DiagnosisView>(host, status, deploy.environment_id, `/deployments/${deploy.id}/diagnoses`)
  const names = useCloud<VariableNames>(
    host,
    status,
    deploy.environment_id,
    diagnosed(diagnosis.data) ? '/variables' : null,
  )
  // The agent on it: its bar replaces the button, and the page stays (it never jumps to an older check).
  const bar = fixBar(host, status)
  const act = bar ? null : <FixButton host={host} status={status} deploy={deploy} />
  const [opened, setOpened] = useState<Record<string, boolean>>({})
  const why =
    'Your agent gets these log lines and works in a separate copy. Its fix goes through the check, and you confirm the deploy.'
  // The agent's fix is checked once a check of another commit exists after the failure: the line leads to it.
  const c = status.check
  const fix =
    c &&
    c.environment_id === deploy.environment_id &&
    c.commit !== deploy.commit.sha &&
    Date.parse(c.checked_at) > Date.parse(deploy.created_at)
      ? c
      : null
  const next = bar ? (
    <p className="iii-cloud-desc">
      {fix ? (
        <>
          Its fix <Mono>{sha7(fix.commit)}</Mono>
          {fix.run?.status === 'running' ? ' is being checked. ' : ` was checked at ${clock(fix.checked_at)}. `}
          <button
            type="button"
            className="iii-cloud-linkbtn"
            onClick={() => go?.({ at: 'deploy', env: deploy.environment_id })}
          >
            See the check
          </button>
          , then you confirm the deploy.
        </>
      ) : (
        'Next: its fix is checked, then you confirm the deploy.'
      )}
    </p>
  ) : null
  const diag = diagnosed(diagnosis.data)
  const missing = diag
    ? missingVariable(
        diag,
        (names.data?.variables ?? []).map((v) => v.name),
      )
    : null
  const desc = (
    <p className="iii-cloud-desc">
      {serving
        ? `${env} still serves #${serving}. Nothing changed for your users.`
        : `Nothing was live on ${env} then, so nobody saw an error.`}
    </p>
  )
  const descShown = serving === undefined ? null : desc
  if (diag) {
    const rows = stageRows(deploy)
    const usual = usualOf(wentLiveOf(status.deploys.filter((x) => x.environment_id === deploy.environment_id)))
    const parts = barParts(deploy, usual, undefined, true)
    const worker = deploy.error?.worker ?? f?.worker
    const secrets = () => go?.({ at: 'secrets', env: deploy.environment_id })
    // A missing variable is the person's alone: the action opens the variables, never the agent.
    const diagAct = missing ? (
      <Button variant="primary" onClick={secrets}>
        {`Set ${missing} in ${env}`}
      </Button>
    ) : (
      act
    )
    const log = diag.evidence.find((e) => e.locator.kind === 'log')
    const file = diag.evidence.find((e) => e.locator.kind === 'file')
    const count = names.data?.variables.length
    const only = 'Only you set variables. Your agent never sets or reads their values.'
    return (
      <div className="iii-cloud-failure iii-cloud-diag">
        <div className="iii-cloud-diag-head">
          <div className="iii-cloud-diag-title">
            <h2 className="iii-cloud-h">
              {missing
                ? `${worker ?? 'The deploy'} stops at start: it needs ${missing}, and ${env} doesn't have it`
                : failureTitle(deploy)}
            </h2>
            {descShown}
          </div>
          {narrow ? null : diagAct}
        </div>
        {bar ? <AgentBar {...bar} /> : null}
        {next}
        <SectionCard
          title="Where it stopped"
          note={origin ? startedLine(origin, deploy.created_at) : stageLine(deploy)}
          flush
        >
          <div className="iii-cloud-diag-stopped">
            <StageBar
              parts={parts}
              scaleMs={barScale([parts.reduce((n, p) => n + p.ms, 0)])}
              label={stageLine(deploy)}
            />
            <div
              className="iii-cloud-diag-legend"
              style={{ '--cols': rows.map((r) => `${LEGEND_WEIGHT[r.key] ?? 1}fr`).join(' ') } as CSSProperties}
            >
              {rows.map((r) => (
                <span key={r.key} className="iii-cloud-diag-stage" data-tone={r.tone}>
                  <span className="iii-cloud-diag-stage-name">
                    {r.tone === 'alert' ? <Dot tone="alert" /> : null}
                    {r.key === 'routes' ? 'Address and certificate' : r.short}
                  </span>
                  <span className="iii-cloud-diag-stage-time">
                    {r.tone === 'edge'
                      ? 'not run'
                      : r.tone === 'alert'
                        ? [`stopped after ${lapse(r.ms)}`, r.detail].filter(Boolean).join(' · ')
                        : lapse(r.ms)}
                  </span>
                </span>
              ))}
            </div>
          </div>
        </SectionCard>
        <SectionCard
          title="Likely cause"
          end={<Chip className="iii-cloud-diag-pill">iii cloud's diagnosis, not tried yet</Chip>}
          flush
        >
          <div className="iii-cloud-diag-cols">
            <div className="iii-cloud-diag-cause">
              <p className="iii-cloud-text">{diag.cause}</p>
              <ol className="iii-cloud-diag-chain" aria-label="Evidence">
                {log ? (
                  <Evidence icon={<Terminal aria-hidden />} label={`In the log, ${seconds(log)}`}>
                    <span className="iii-cloud-diag-line">{log.excerpt}</span>
                  </Evidence>
                ) : null}
                {file && file.locator.kind === 'file' ? (
                  <Evidence
                    icon={<FileCode aria-hidden />}
                    label={
                      <>
                        {`In ${sha7(file.locator.commit)}, `}
                        <Mono>{file.locator.path}</Mono>
                      </>
                    }
                  >
                    <span className="iii-cloud-diag-code">
                      {(file.excerpt ?? '').split('\n').map((l, i) => (
                        <span key={i} className="iii-cloud-diag-codeline">
                          <span>{file.locator.kind === 'file' ? file.locator.lines.start + i : ''}</span>
                          <span>{l}</span>
                        </span>
                      ))}
                    </span>
                  </Evidence>
                ) : null}
                {missing && count != null ? (
                  <Evidence icon={<Braces aria-hidden />} label={`In ${env}'s variables`}>
                    <span className="iii-cloud-diag-names">
                      {`${count} names, none of them ${missing}`}
                      <button type="button" className="iii-cloud-linkbtn iii-cloud-small" onClick={secrets}>
                        See them
                      </button>
                    </span>
                  </Evidence>
                ) : null}
              </ol>
            </div>
            <div className="iii-cloud-diag-todo">
              <span className="iii-cloud-lbl iii-cloud-faint">What to do</span>
              <p className="iii-cloud-diag-step-text">
                {missing ? `Set ${missing} in ${env}, then deploy #${deploy.number} again.` : diag.nextStep}
              </p>
              <span className="iii-cloud-diag-note">{missing ? only : why}</span>
              {readLines}
              <a className="iii-cloud-link iii-cloud-small" href={deploy.console_url} target="_blank" rel="noreferrer">
                Full log in iii cloud
              </a>
            </div>
          </div>
        </SectionCard>
        {narrow && diagAct ? (
          <div className="iii-cloud-recbar">
            {diagAct}
            <span className="iii-cloud-desc">{missing ? only : why}</span>
          </div>
        ) : null}
      </div>
    )
  }
  const rows = stageRows(deploy)
  const failedRows = rows.filter((r) => r.tone === 'alert')
  const notRun = rows.filter((r) => r.tone === 'edge')
  const sha = sha7(deploy.commit.sha)
  const steps: CheckLine[] = [
    ...rows
      .filter((r) => r.tone !== 'edge')
      .map(
        (r): CheckLine => ({
          key: r.key,
          name: r.short,
          mark: r.tone === 'ok' ? 'ok' : r.tone === 'alert' ? 'bad' : r.tone === 'live' ? 'work' : 'wait',
          sub: r.detail ?? '',
          state: r.tone === 'alert' ? `failed${r.ms != null ? ` · ${lapse(r.ms)}` : ''}` : r.time,
          opens: r.tone === 'alert',
          foot: null,
          body:
            r.tone === 'alert' ? (
              <>
                <div className="iii-cloud-stopped">
                  {f?.silent ? <p className="iii-cloud-text">The command exited without printing an error.</p> : null}
                  {hint ? <p className="iii-cloud-text">{hint}</p> : null}
                  {f?.release_command ? (
                    <p className="iii-cloud-text">
                      Release command: <Mono>{f.release_command}</Mono>
                    </p>
                  ) : null}
                  {lines.length ? <LogLines lines={fromFirstError(lines)} /> : null}
                </div>
                <div className="iii-cloud-stopped-foot">
                  {readLines}
                  <a
                    className="iii-cloud-link iii-cloud-small"
                    href={deploy.console_url}
                    target="_blank"
                    rel="noreferrer"
                  >
                    Full log in iii cloud
                  </a>
                </div>
              </>
            ) : null,
        }),
      ),
    ...(notRun.length
      ? [
          {
            key: 'not-run',
            name: notRun.map((r) => r.short).join(' · '),
            mark: 'wait' as const,
            sub: "Didn't run",
            state: 'not run',
            opens: false,
            foot: null,
            body: null,
          },
        ]
      : []),
  ]
  return (
    <div className="iii-cloud-failure iii-cloud-cs" data-narrow={narrow ? '' : undefined}>
      <div className="iii-cloud-rec-head">
        <div className="iii-cloud-rec-title">
          <span className="iii-cloud-row">
            <h2 className="iii-cloud-h">{failureTitle(deploy)}</h2>
            <StatePill state={{ label: 'Failed', tone: 'alert' }} />
          </span>
          <p className="iii-cloud-desc">
            {`#${deploy.number} · `}
            <Mono>{sha}</Mono>
            {` · started ${when(deploy.created_at)}${origin ? ` · ${origin.origin}` : ''}${origin ? (origin.checked ? ' · checked first' : ' · not checked first') : ''}`}
          </p>
          {descShown}
          {act && !narrow ? <p className="iii-cloud-desc">{why}</p> : null}
        </div>
        {narrow ? null : act}
      </div>
      {bar ? <AgentBar {...bar} /> : null}
      {next}
      <SectionCard
        title="Where it stopped"
        note={`${failedRows.length} of ${rows.length} steps failed${deploy.finished_at ? ` · ended ${clock(deploy.finished_at)}` : ''}`}
        flush
      >
        <LineList lines={steps} opened={opened} setOpened={setOpened} />
      </SectionCard>
      {narrow && act ? (
        <div className="iii-cloud-recbar">
          {act}
          <span className="iii-cloud-desc">{why}</span>
        </div>
      ) : null}
    </div>
  )
}
