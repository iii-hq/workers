import type { Host } from '@iii-dev/console-ui'
import { Button, Chip } from '@iii-dev/console-ui'
import { Braces, FileCode, Terminal } from 'lucide-react'
import { type CSSProperties, type ReactNode, useEffect, useRef } from 'react'
import { useCloud } from './api'
import { clock, useLaunch } from './asked'
import { handOff, openAgentChat } from './handoff'
import {
  activeSameKind,
  barParts,
  diagnosed,
  failedStage,
  failureWords,
  missingVariable,
  type Origin,
  sendLabel,
  servingDeploy,
  sha7,
  stageRows,
  usualOf,
  wentLiveOf,
} from './model'
import { Dot, Mono, SectionCard } from './parts'
import type { Route } from './route'
import { barScale, StageBar } from './StageBar'
import type { Deploy, DiagnosisEvidence, DiagnosisView, Status, VariableNames } from './types'

/** The failure in one plain sentence: the worker's title, else the stage and what happened there. */
export function failureTitle(d: Deploy): string {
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

const ORDINAL = ['first', 'second', 'third', 'fourth', 'fifth', 'sixth', 'seventh']
const COUNT = ['none', 'one', 'two', 'three', 'four', 'five', 'six', 'seven']

/** "Plan ✓ · Build ✓ · Database and secrets ✕ · Workers not run · Address not run": where the deployment stopped. */
export function stageLine(d: Deploy): string {
  return stageRows(d)
    .map(
      (r) =>
        `${r.short}${r.tone === 'ok' ? ' ✓' : r.tone === 'alert' ? ' ✕' : r.tone === 'live' ? ' running' : ' not run'}`,
    )
    .join(' · ')
}

/** "Database and secrets, the third of five stages": the stage a failed deployment stopped at, for the narrow record. */
export function stoppedAt(d: Deploy): string {
  const rows = stageRows(d)
  const at = rows.findIndex((r) => r.tone === 'alert')
  if (at < 0) return failedStage(d)
  return `${rows[at].short}, the ${ORDINAL[at] ?? `number ${at + 1}`} of ${COUNT[rows.length] ?? rows.length} stages`
}

/** Log lines in the shared pre, scrolled to the end, where the error is. */
export function LogLines({ lines }: { lines: string[] }) {
  const ref = useRef<HTMLPreElement>(null)
  const text = lines.join('\n')
  useEffect(() => {
    const el = ref.current
    if (el) el.scrollTop = el.scrollHeight
  }, [text])
  return (
    <pre className="iii-cloud-log" ref={ref}>
      {text}
    </pre>
  )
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
 * The failure handed to the agent, from the page: "Fix with your agent" (or `label`), then the Deploy place, where
 * its fix goes through the check. While the agent is on it, the way into its chat.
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
 * A failed deployment's record: the cause as the title with "Fix with your agent", `children` (the facts, the
 * record's three cells) under it, then "Where it stopped" with the stage line, the explanation and the last
 * log lines. "Fix with your agent" hands the failure to the agent, then goes to the Deploy place (`go`).
 * On a narrow pane the action is a bar at the bottom.
 */
export function FailureCard({
  host,
  status,
  deploy,
  servingNumber,
  narrow = false,
  go,
  origin,
  children,
}: {
  host: Host
  status: Status
  deploy: Deploy
  /** The number of the deployment that still serves; undefined: the worker's newest ready one. */
  servingNumber?: number | null
  narrow?: boolean
  go?: (r: Route) => void
  /** Who started it and from where: the "Where it stopped" note when iii cloud has a diagnosis. */
  origin?: Origin
  children?: ReactNode
}) {
  const f = deploy.failure
  const hint = f ? f.hint : deploy.error?.hint
  const env = status.project?.environments.find((e) => e.id === deploy.environment_id)?.name ?? 'the environment'
  const serving =
    servingNumber === undefined ? (servingDeploy(status, deploy.environment_id)?.number ?? null) : servingNumber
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
  const act = <FixButton host={host} status={status} deploy={deploy} go={go} />
  const why =
    'Your agent gets these log lines and works in a separate copy. Its fix goes through the check, and you confirm the deploy.'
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
            {desc}
          </div>
          {narrow ? null : diagAct}
        </div>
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
        {narrow ? (
          <div className="iii-cloud-recbar">
            {diagAct}
            <span className="iii-cloud-desc">{missing ? only : why}</span>
          </div>
        ) : null}
      </div>
    )
  }
  return (
    <div className="iii-cloud-failure">
      <div className="iii-cloud-rec-head">
        <div className="iii-cloud-rec-title">
          <h2 className="iii-cloud-h">{failureTitle(deploy)}</h2>
          <p className="iii-cloud-desc">
            {serving
              ? `${env} still serves #${serving}. Nothing changed for your users.`
              : `Nothing was live on ${env} then, so nobody saw an error.`}
          </p>
        </div>
        {narrow ? null : act}
      </div>
      {children}
      <SectionCard title="Where it stopped" note={stageLine(deploy)} flush>
        <div className="iii-cloud-stopped">
          {f?.silent ? <p className="iii-cloud-text">The command exited without printing an error.</p> : null}
          {hint ? <p className="iii-cloud-text">{hint}</p> : null}
          {f?.release_command ? (
            <p className="iii-cloud-text">
              Release command: <Mono>{f.release_command}</Mono>
            </p>
          ) : null}
          {lines.length ? <LogLines lines={lines} /> : null}
        </div>
        <div className="iii-cloud-stopped-foot">
          {narrow ? null : <span className="iii-cloud-desc">{why}</span>}
          {readLines}
          <a className="iii-cloud-link iii-cloud-small" href={deploy.console_url} target="_blank" rel="noreferrer">
            Full log in iii cloud
          </a>
        </div>
      </SectionCard>
      {narrow ? (
        <div className="iii-cloud-recbar">
          {act}
          <span className="iii-cloud-desc">{why}</span>
        </div>
      ) : null}
    </div>
  )
}
