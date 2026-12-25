// The fix of a conversation, above the box where the person writes: ready with its button, on its way up step by step,
// live, or stopped (D-229). The button is the one of Needs you, and presses it: the agent of the fix deploys nothing.
import type { Host, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ExternalLink } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { sameCommit } from './commits'
import { type FixStatus, fixName, lineOf, namedFix, useFixes } from './fixLine'
import { isFixOf, useFixWaits } from './fixWaits'
import { useStatusSnapshot } from './hub'
import { type Mark, MarkIcon } from './marks'
import { failedStage, isFailedDeploy, needsAction, PAGE_ID, planHeld, sendingTo, stageRows } from './model'
import { openDeploy } from './openDeploy'
import { NewTabHint } from './parts'
import type { Deploy, Status } from './types'

/**
 * Of the chat's fixes that are ready or went up, the one that goes live for the newest of them: itself, or the one that
 * has it too. One that went up stays while its agent answers what the person asks of it.
 */
export function fixOfChat(fixes: readonly FixStatus[], sessionId: string): FixStatus | null {
  const goes = fixes
    .filter((f) => f.session_id === sessionId)
    .flatMap((f) => {
      const other = f.goes_with ?? f.fixed_by?.handoff_id
      const one = other ? fixes.find((x) => x.handoff_id === other) : f
      return one && ((one.state === 'ready' && one.commit) || one.deployed) ? [one] : []
    })
  // One that went up and is not `ready` has no date: at work now, it is the newest.
  const at = (f: FixStatus) =>
    Date.parse(f.checked_at ?? '') || (f.state === 'stopped' || f.state === 'failed' ? 0 : Number.MAX_VALUE)
  return goes.sort((a, b) => at(b) - at(a))[0] ?? null
}

const elsewhere = (s: Status) => [...(s.running_deploys ?? []), ...(s.fix_deploys ?? [])]

/** The deployment that took `fix`: of its check (a merge makes a commit of its own), else of its commit. */
export function deployOfFix(s: Status, fix: FixStatus): Deploy | null {
  // Of another project than the one this screen is on, too, and also once it ended (D-233).
  const known = [...s.deploys, ...elsewhere(s).map((r) => r.deploy)]
  const has = (d: Deploy) =>
    d.id === fix.deployed ||
    (fix.check_id && d.check_id ? d.check_id === fix.check_id : !!fix.commit && sameCommit(d.commit.sha, fix.commit))
  return (
    known.filter((d) => d.environment_id === fix.environment_id && has(d)).sort((a, b) => b.number - a.number)[0] ??
    null
  )
}

const nameOf = (fix: FixStatus, other: string) =>
  fixName({ number: fix.deployment_number ?? null, worker: fix.worker }, other)
/** On its way, and live: "Your commits are live", as My work says it, of what fixes nothing (D-237). */
const words = (fix: FixStatus): [going: string, live: string] =>
  fix.about !== 'unpublished'
    ? [`Deploying ${nameOf(fix, 'the fix')}`, `${nameOf(fix, 'The fix')} is live`]
    : fix.takes
      ? ['Deploying your commits', 'Your commits are live']
      : ['Deploying', 'It is live']

function Bar({
  mark,
  title,
  detail,
  steps,
  children,
}: {
  mark: Mark
  title: string
  detail?: ReactNode
  steps?: Deploy
  children?: ReactNode
}) {
  return (
    <section className="iii-cloud-fixbar" data-mark={mark} data-chat-wide aria-label="What this conversation puts live">
      <MarkIcon mark={mark} decorative />
      <div className="iii-cloud-fixbar-text">
        <b role="status">{title}</b>
        {steps ? (
          <span className="iii-cloud-fixbar-steps" aria-hidden>
            {stageRows(steps).map((r) => (
              <i key={r.key} data-tone={r.tone} />
            ))}
          </span>
        ) : null}
        {detail ? <span title={typeof detail === 'string' ? detail : undefined}>{detail}</span> : null}
      </div>
      {children}
    </section>
  )
}

function Waits({
  host,
  status,
  fixes,
  fix,
}: {
  host: Host
  status: Status
  fixes: readonly FixStatus[]
  fix: FixStatus
}) {
  const envId = fix.environment_id
  const item = useFixWaits(host, status, envId, true)
  const waits = isFixOf(item, fix.commit) ? item : null
  const d = deployOfFix(status, fix)
  const from = elsewhere(status).find((r) => r.deploy.id === d?.id)
  const env = status.project?.environments.find((e) => e.id === envId)
  const place = env?.name ?? from?.environment_name
  const inPlace = place ? ` · ${place}` : ''
  const { environment } = status.project ?? {}
  const url = environment?.id === envId ? environment.url : null

  if (waits && !(waits.going && d)) {
    const { title, detail, next } = namedFix(waits, lineOf(fixes, status, envId, Date.now(), fix.commit)) ?? waits
    return (
      <Bar mark={waits.going ? 'work' : waits.deploys ? 'ok' : 'warn'} title={title} detail={detail}>
        {next ? (
          <Button size="sm" variant="primary" disabled={next.busy} onClick={next.run}>
            {next.label}
          </Button>
        ) : null}
      </Bar>
    )
  }
  if (!d) {
    // A page that was opened after the press doesn't know of it: what is being sent says it.
    const sending = sendingTo(status, envId)
    if (!sending || !sameCommit(sending, fix.commit ?? '')) return null
    return <Bar mark="work" title={`${words(fix)[0]}${inPlace}`} detail="Starting" />
  }
  const n = `#${d.number}`
  // A project that isn't the one in use is read as it is: nothing is taken up to show it.
  const route =
    !env && from?.cloud_project_id
      ? { at: 'env', env: envId, cloud_project: from.cloud_project_id, deployment: d.number }
      : openDeploy(d)
  const open = (label: string, variant: 'primary' | 'secondary' = 'secondary') => (
    <Button size="sm" variant={variant} onClick={() => host.panels?.open({ pageId: PAGE_ID, context: route as never })}>
      {label}
    </Button>
  )
  if (needsAction(d) && !planHeld(d))
    return (
      <Bar mark="warn" title={`${n} waits for your OK${inPlace}`} detail="Nothing changes until you approve it.">
        {open('Review', 'primary')}
      </Bar>
    )
  if (isFailedDeploy(d) || planHeld(d))
    return (
      <Bar mark="bad" title={`${n} failed at ${failedStage(d)}${inPlace}`} detail="What was live keeps serving.">
        {open('Open')}
      </Bar>
    )
  if (d.outcome === 'running') {
    const now = stageRows(d).find((r) => r.tone === 'live')
    return (
      <Bar mark="work" title={`Deploying ${n}${inPlace}`} steps={d} detail={now?.short ?? 'Starting'}>
        {open('Open')}
      </Bar>
    )
  }
  // Canceled, or something newer took its place: it is no longer this conversation's news.
  if (d.outcome !== 'ready') return null
  return (
    <Bar mark="ok" title={words(fix)[1]} detail={`In ${n}${inPlace}`}>
      {url ? (
        <Button asChild size="sm" variant="secondary">
          <a href={url} target="_blank" rel="noreferrer">
            Visit
            <ExternalLink aria-hidden />
            <NewTabHint />
          </a>
        </Button>
      ) : (
        open('Open')
      )}
    </Bar>
  )
}

function FixInChat({ host, sessionId }: { host: Host; sessionId: string }) {
  const { fixes } = useFixes(host)
  const fix = fixOfChat(fixes, sessionId)
  return fix ? <WithStatus host={host} fixes={fixes} fix={fix} /> : null
}

/** The status is read only by a conversation that has a fix. */
function WithStatus({ host, ...rest }: { host: Host; fixes: readonly FixStatus[]; fix: FixStatus }) {
  const status = useStatusSnapshot(host)
  return status ? <Waits host={host} status={status} {...rest} /> : null
}

export const fixInChat = (host: Host): SessionTurnSummaryRegistration => ({
  id: 'iii-cloud-fix',
  render: ({ sessionId }) => <FixInChat host={host} sessionId={sessionId} />,
})
