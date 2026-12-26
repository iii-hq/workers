// The fix of a conversation, above the box where the person writes: ready with its button, on its way up step by step,
// live, or stopped (D-229). The button is the one of Needs you, and presses it: the agent of the fix deploys nothing.
// Work that was asked for here and goes on in a conversation of its own is said here too, with the way to it (D-301).
import type { Host, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ExternalLink, MessageSquare } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { sameCommit } from './commits'
import { type FixStatus, fixName, lineOf, NOT_YET, namedFix, turnWord, useFixes } from './fixLine'
import { isFixOf, useFixWaits } from './fixWaits'
import { canOpenChat, openChatFor } from './handoff'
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

/**
 * What was asked for in this conversation and goes on in another one, or waits its turn with none yet: the newest asked
 * first, and those that are over after the ones that are not.
 */
export function askedIn(fixes: readonly FixStatus[], sessionId: string, s: Status): FixStatus[] {
  const over = (f: FixStatus) => {
    const d = deployOfFix(s, f)
    return d ? d.outcome !== 'running' : f.state === 'failed'
  }
  // The worker lists them in the order they were asked for.
  const asked = [...fixes]
    .reverse()
    .filter((f) => f.asked_in?.includes(sessionId) && (f.waits_for || f.session_id !== sessionId))
    .map((f) => fixes.find((x) => x.handoff_id === (f.goes_with ?? f.fixed_by?.handoff_id)) ?? f)
    .filter((f) => f.state !== 'stopped' || f.deployed)
  return [...new Set(asked)].sort((a, b) => Number(over(a)) - Number(over(b)))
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

type Said = { host: Host; status: Status; fixes: readonly FixStatus[] }

/** Work of another conversation while its agent has it: in its own, the conversation itself shows all of this. */
function AtWork({ fix, chat }: { fix: FixStatus; chat: (label?: string) => ReactNode }) {
  const mends = fix.about !== 'unpublished'
  const your = fix.takes ? 'Your commits wait' : 'It waits'
  if (fix.waits_for)
    return (
      <Bar
        mark="wait"
        title={mends ? nameOf(fix, 'Your fix') : fix.takes ? 'Your commits' : 'Your deploy'}
        detail={turnWord(fix.waits_for.position)}
      />
    )
  if (fix.state === 'asking')
    return (
      <Bar mark="warn" title={`${mends ? 'The fix waits' : your} for you`} detail="Its agent asks you">
        {chat('Answer')}
      </Bar>
    )
  if (fix.state === 'starting' || fix.state === 'working')
    return (
      <Bar
        mark="work"
        title="An agent is on it"
        detail={`You press ${mends ? 'Deploy the fix' : 'Deploy'} when it is ready.`}
      >
        {chat()}
      </Bar>
    )
  if (fix.state !== 'failed') return null
  const notYet = NOT_YET[fix.why ?? '']
  if (notYet) return <Bar mark="warn" title={notYet} />
  const could = mends ? 'fix it' : fix.takes ? 'get them ready' : 'get it ready'
  return (
    <Bar mark="bad" title={`The agent couldn't ${could}`} detail="Its chat says why.">
      {chat()}
    </Bar>
  )
}

/** The first of `works` there is something to say of. `own`: it is the conversation's, and the others were asked for in it. */
function Waits({ host, status, fixes, works, own }: Said & { works: readonly FixStatus[]; own: boolean }) {
  const [fix, ...rest] = works
  const envId = fix.environment_id
  const item = useFixWaits(host, status, envId, true)
  const waits = isFixOf(item, fix.commit) ? item : null
  const d = deployOfFix(status, fix)
  const from = elsewhere(status).find((r) => r.deploy.id === d?.id)
  const env = status.project?.environments.find((e) => e.id === envId)
  const place = env?.name ?? from?.environment_name
  const inPlace = place ? ` · ${place}` : ''
  // Its own conversation needs no way to itself.
  const chat = (label?: string) =>
    !own && fix.session_id && !fix.waits_for && canOpenChat(host) ? (
      <Button
        size="sm"
        variant={label ? 'primary' : 'secondary'}
        onClick={() =>
          host.chat?.openConversation
            ? host.chat.openConversation(fix.session_id)
            : void openChatFor(host, fix.session_id)
        }
      >
        {label ?? (
          <>
            <MessageSquare aria-hidden />
            Open chat
          </>
        )}
      </Button>
    ) : null
  const other = rest.length ? (
    <Waits key={rest[0].handoff_id} host={host} status={status} fixes={fixes} works={rest} own={false} />
  ) : null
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
        {chat()}
      </Bar>
    )
  }
  if (!d) {
    // A page that was opened after the press doesn't know of it: what is being sent says it.
    const sending = sendingTo(status, envId)
    if (sending && sameCommit(sending, fix.commit ?? ''))
      return (
        <Bar mark="work" title={`${words(fix)[0]}${inPlace}`} detail="Starting">
          {chat()}
        </Bar>
      )
    // One that is ready and doesn't wait any more is over.
    return own || fix.state === 'ready' ? other : <AtWork fix={fix} chat={chat} />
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
        {chat()}
      </Bar>
    )
  if (isFailedDeploy(d) || planHeld(d))
    return (
      <Bar mark="bad" title={`${n} failed at ${failedStage(d)}${inPlace}`} detail="What was live keeps serving.">
        {open('Open')}
        {chat()}
      </Bar>
    )
  if (d.outcome === 'running') {
    const now = stageRows(d).find((r) => r.tone === 'live')
    return (
      <Bar mark="work" title={`Deploying ${n}${inPlace}`} steps={d} detail={now?.short ?? 'Starting'}>
        {open('Open')}
        {chat()}
      </Bar>
    )
  }
  // Canceled, or something newer took its place: it is no longer this conversation's news.
  if (d.outcome !== 'ready') return other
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
      {chat()}
    </Bar>
  )
}

function FixInChat({ host, sessionId }: { host: Host; sessionId: string }) {
  const { fixes } = useFixes(host)
  const fix = fixOfChat(fixes, sessionId)
  const has = fix || fixes.some((f) => f.asked_in?.includes(sessionId))
  return has ? <WithStatus host={host} fixes={fixes} fix={fix} sessionId={sessionId} /> : null
}

/** The status is read only by a conversation that has a fix, or asked for one. */
function WithStatus({
  host,
  fixes,
  fix,
  sessionId,
}: {
  host: Host
  fixes: readonly FixStatus[]
  fix: FixStatus | null
  sessionId: string
}) {
  const status = useStatusSnapshot(host)
  if (!status) return null
  const asked = askedIn(fixes, sessionId, status).filter((f) => f !== fix)
  const works = fix ? [fix, ...asked] : asked
  return works.length ? <Waits host={host} status={status} fixes={fixes} works={works} own={!!fix} /> : null
}

export const fixInChat = (host: Host): SessionTurnSummaryRegistration => ({
  id: 'iii-cloud-fix',
  render: ({ sessionId }) => <FixInChat host={host} sessionId={sessionId} />,
})
