// The fix of a conversation, above the box where the person writes: ready with its button, on its way up step by step,
// live, or stopped (D-229). The button is the one of Needs you, and presses it: the agent of the fix deploys nothing.
// Work that was asked for here and goes on in a conversation of its own is said here too, with the way to it (D-301).
import type { Host, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ExternalLink, MessageSquare } from '@iii-workers/icons'
import { type ReactNode, useEffect, useId, useState } from 'react'
import { useCloud, useDeployments } from './api'
import { sameCommit } from './commits'
import { FixCard, FixSigns, FixTile, fixNote, OnMessageTile } from './FixReady'
import { type FixStatus, fixName, lineOf, NOT_YET, namedFix, turnWord, useFixes, useOnMessage } from './fixLine'
import { isFixOf, useAsked, useFixWaits } from './fixWaits'
import { canOpenChat, openChatFor } from './handoff'
import { useStatusSnapshot } from './hub'
import { type Mark, MarkIcon } from './marks'
import { failedStage, isFailedDeploy, needsAction, PAGE_ID, planHeld, sendingTo, stageRows } from './model'
import { newEnvironmentWhy } from './NewEnvDialog'
import { openDeploy } from './openDeploy'
import { NewTabHint } from './parts'
import { inProduction, useLinkedProject } from './production'
import type { CloudDeployment, Deploy, Status } from './types'

/**
 * Of the chat's fixes that are ready, or were until the person wrote, or went up, the one that goes live for the newest of them: itself, or the one that
 * has it too. One that went up stays while its agent answers what the person asks of it.
 */
export function fixOfChat(fixes: readonly FixStatus[], sessionId: string): FixStatus | null {
  const goes = fixes
    .filter((f) => f.session_id === sessionId)
    .flatMap((f) => {
      const other = f.goes_with ?? f.fixed_by?.handoff_id
      const one = other ? fixes.find((x) => x.handoff_id === other) : f
      return one && ((one.state === 'ready' && one.commit) || one.on_message || one.deployed) ? [one] : []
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
/** On its way, and live in production: "Your commits are live", as My work says it, of what fixes nothing (D-237). */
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

/** The name this machine goes by in iii cloud, asked for only where it is said. */
function useMachineName(host: Host): string | null {
  const [name, setName] = useState<string | null>(null)
  useEffect(() => {
    let on = true
    host.iii
      .call<{ machine_name?: string } | null>('control-plane::federation::get', {})
      .then((answer) => on && setName(answer?.machine_name || null))
      .catch(() => undefined)
    return () => {
      on = false
    }
  }, [host])
  return name
}

/** A fix that waits for its deploy, with what it changes (D-330). */
function ReadyBar({
  host,
  fix,
  mark,
  title,
  note,
  children,
}: {
  host: Host
  fix: FixStatus
  mark: Mark
  title: string
  note: string
  children?: ReactNode
}) {
  const machine = useMachineName(host)
  return (
    <section
      className="iii-cloud-fixbar iii-cloud-fx"
      data-mark={mark}
      data-chat-wide
      aria-label="What this conversation puts live"
    >
      <div className="iii-cloud-fx-in">
        <div className="iii-cloud-fx-head">
          <FixTile fix={fix} />
          <div className="iii-cloud-fx-text">
            <b role="status">{title}</b>
            <FixSigns fix={fix} machine={machine} />
            {note ? <span className="iii-cloud-fx-note">{note}</span> : null}
          </div>
        </div>
        <FixCard fix={fix} changes={fix.changes ?? []} />
        <div className="iii-cloud-fx-go">{children}</div>
      </div>
    </section>
  )
}

/** A fix that was ready, with its agent on what the person wrote since: there is nothing to press (D-331). */
function OnMessageBar({ fix, children }: { fix: FixStatus; children?: ReactNode }) {
  return (
    <section
      className="iii-cloud-fixbar iii-cloud-fx"
      data-mark="work"
      data-chat-wide
      aria-label="What this conversation puts live"
    >
      <div className="iii-cloud-fx-in">
        <div className="iii-cloud-fx-head">
          <OnMessageTile />
          <div className="iii-cloud-fx-text">
            <b role="status">Its agent is on your message</b>
          </div>
        </div>
        <FixCard fix={fix} changes={fix.changes ?? []} />
        {children ? <div className="iii-cloud-fx-go">{children}</div> : null}
      </div>
    </section>
  )
}

/** It was live, now or before: one that something newer took the place of before all of it ran never was. */
const wasLive = (d: Pick<CloudDeployment | Deploy, 'status' | 'stages'>) =>
  d.status === 'ready' ||
  (d.status === 'replaced' && !!d.stages?.length && d.stages.every((s) => ['passed', 'skipped'].includes(s.status)))

/** The deployment the last work of a conversation went out in, as the machine keeps it once no list has that work. */
type WentOut = {
  deployment_id: string
  number: number
  environment_id: string
  /** It fixed something: else it took the person's commits. */
  fix: boolean
  cloud_project_id?: string
  /** Its commit, which the one of the deployment may be a merge of. */
  commit?: string | null
}

/**
 * What a work put live: that it is live, and once something newer is, that it went live and in which deployment, for as
 * long as it is the last work of its conversation (D-317). Whether it ever was, and what is live now, iii cloud says.
 * Live is production's word: in another environment the title names it, and the way to production comes next (D-346).
 */
function Live({
  host,
  status,
  out,
  known,
  title,
  chat,
  children,
}: {
  host: Host
  status: Status
  out: WentOut
  /** This machine saw it live: that doesn't wait for iii cloud to be read. */
  known?: boolean
  /** Of what production has. */
  title: string
  chat?: ReactNode
  /** Where there is nothing to say of it. */
  children?: ReactNode
}) {
  const { deployment_id: id, environment_id: envId, number } = out
  const way = useId()
  const list = useDeployments(host, status, envId).data?.deployments
  const listed = list?.find((d) => d.id === id)
  // The list has the newest ones.
  const old = useCloud<CloudDeployment>(host, status, envId, list && !listed && !known ? `/deployments/${id}` : null)
  const it = listed ?? old.data
  const inUse = status.project?.environments.find((e) => e.id === envId)
  const from = elsewhere(status).find((r) => r.deploy.id === id)
  const linked = useLinkedProject(host, inUse ? status.project?.path : from?.path, envId, status.refreshed_at)
  if (!known && !(it && wasLive(it))) return children
  const seen = [...status.deploys, ...elsewhere(status).map((r) => r.deploy)]
  const mine = seen.find((d) => d.id === id)
  const here = seen.filter((d) => d.environment_id === envId && d.outcome === 'ready').map((d) => d.number)
  const now = Math.max(list?.find((d) => d.current)?.number ?? 0, ...here)
  const env = linked?.environments.find((e) => e.id === envId) ?? inUse
  const place = env?.name ?? from?.environment_name
  const has = env?.production ? 'has' : linked && inProduction(linked, [out.commit, mine?.commit.sha, it?.commit?.sha])
  const project = from?.cloud_project_id ?? out.cloud_project_id ?? linked?.id
  // A project that isn't the one in use is read as it is: nothing is taken up to show it.
  const go = (to: string, d?: { id: string; number: number }, more?: object) => {
    const context = inUse
      ? { at: 'env', env: to, ...(d && { deploy: d.id }), ...more }
      : { at: 'env', env: to, cloud_project: project, ...(d && { deployment: d.number }) }
    host.panels?.open({ pageId: PAGE_ID, context: context as never })
  }
  const open = (label: string, to = envId, d = { id, number }) =>
    inUse || project ? (
      <Button size="sm" variant="secondary" onClick={() => go(to, d)}>
        {label}
      </Button>
    ) : null
  if (now > number && !(has === 'has' && !env?.production)) {
    const where = env && !env.production ? `${env.name} #${number}` : `#${number}`
    return (
      <Bar mark="note" title={`${out.fix ? 'The fix' : 'Your commits'} went live in ${where} · #${now} is live now`}>
        {open(`Open #${number}`)}
        {chat}
      </Bar>
    )
  }
  const production = linked?.environments.find((e) => e.production)
  const url =
    linked?.environments.find((e) => e.id === envId)?.url ??
    (inUse && status.project?.environment?.id === envId ? status.project.environment.url : null)
  const visit = (url: string, of?: string | null) => (
    <Button asChild size="sm" variant="secondary">
      <a href={url} target="_blank" rel="noreferrer">
        {of ? `Visit ${of}` : 'Visit'}
        <ExternalLink aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  )
  if (has === 'has') {
    const its = env?.production ? null : production?.current
    const site = env?.production ? url : production?.url
    return (
      <Bar mark="ok" title={title} detail="Production has it">
        <span className="iii-cloud-fixbar-go">
          {site ? visit(site) : null}
          {its && production ? open(`Open #${its.number}`, production.id, its) : open(`Open #${number}`)}
        </span>
        {chat}
      </Bar>
    )
  }
  const role = status.connection.teams.find((t) => t.id === linked?.team_id)?.role ?? ''
  const publishes = /^(owner|admin|developer)$/i.test(role)
  return (
    <Bar
      mark="ok"
      title={place ? `${out.fix ? 'The fix is live' : 'Live'} in ${place}` : title}
      detail={
        has === 'lacks'
          ? "Production doesn't have it yet"
          : has === 'none'
            ? 'There is no production yet'
            : `In #${number}`
      }
    >
      <span className="iii-cloud-fixbar-go">
        {url ? visit(url, place) : open('Open')}
        {has === 'lacks' && production && publishes ? (
          <>
            <Button size="sm" variant="primary" aria-describedby={way} onClick={() => go(production.id)}>
              Take it to production
            </Button>
            <span id={way} className="iii-cloud-sr">
              Shows the way to production. Nothing changes until you press Deploy.
            </span>
          </>
        ) : null}
        {has === 'none' && inUse && !newEnvironmentWhy(status) ? (
          <Button size="sm" variant="primary" onClick={() => go(envId, undefined, { newEnv: 'production' })}>
            Set up production
          </Button>
        ) : null}
      </span>
      {chat}
    </Bar>
  )
}

type Said = { host: Host; status: Status; fixes: readonly FixStatus[] }

/** What the agent of another conversation asks, which is answered there. */
function Asks({
  host,
  sessionId,
  title,
  children,
}: {
  host: Host
  sessionId: string
  title: string
  children: ReactNode
}) {
  const asked = useAsked(host, sessionId)
  return (
    <Bar mark="warn" title={title} detail={asked ?? 'Its agent asks you'}>
      {children}
    </Bar>
  )
}

/** Work of another conversation while its agent has it: in its own, the conversation itself shows all of this. */
function AtWork({ host, fix, chat }: { host: Host; fix: FixStatus; chat: (label?: string) => ReactNode }) {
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
      <Asks host={host} sessionId={fix.session_id} title={`${mends ? 'The fix waits' : your} for you`}>
        {chat('Answer')}
      </Asks>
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

/**
 * The first of `works` there is something to say of. `own`: it is the conversation's, and the others were asked for in it.
 * `before`: what is said where none of them has anything.
 */
function Waits({
  host,
  status,
  fixes,
  works,
  own,
  before,
}: Said & { works: readonly FixStatus[]; own: boolean; before: ReactNode }) {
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
    <Waits
      key={rest[0].handoff_id}
      host={host}
      status={status}
      fixes={fixes}
      works={rest}
      own={false}
      before={before}
    />
  ) : (
    before
  )

  // One that was pressed before the message goes as it was.
  const sent = sameCommit(sendingTo(status, envId) ?? '', fix.commit ?? '')
  if (fix.on_message && !d && !waits?.going && !sent) return <OnMessageBar fix={fix}>{chat()}</OnMessageBar>
  if (waits && !(waits.going && d)) {
    const line = lineOf(fixes, status, envId, Date.now(), fix.commit)
    const { title, detail, next } = namedFix(waits, line) ?? waits
    const press = (
      <>
        {next ? (
          <Button
            size="sm"
            variant="primary"
            disabled={next.busy}
            title={waits.deploys && fix.pull_request ? `Merges PR #${fix.pull_request} and puts it live` : undefined}
            onClick={next.run}
          >
            {next.label}
          </Button>
        ) : null}
        {chat()}
      </>
    )
    if (!waits.going && fix.changes?.length && fix.about !== 'unpublished') {
      const also = line.ready?.also ? `With ${line.ready.also}.` : null
      return (
        <ReadyBar
          host={host}
          fix={fix}
          mark={waits.deploys ? 'note' : 'warn'}
          title={`${nameOf(fix, 'Fix')} ready`}
          note={[also, fixNote(waits.detail)].filter(Boolean).join(' ')}
        >
          {press}
        </ReadyBar>
      )
    }
    return (
      <Bar mark={waits.going ? 'work' : waits.deploys ? 'ok' : 'warn'} title={title} detail={detail}>
        {press}
      </Bar>
    )
  }
  if (!d) {
    // A page that was opened after the press doesn't know of it: what is being sent says it.
    if (sent)
      return (
        <Bar mark="work" title={`${words(fix)[0]}${inPlace}`} detail="Starting">
          {chat()}
        </Bar>
      )
    // One that is ready and doesn't wait any more is over.
    return own || fix.state === 'ready' ? other : <AtWork host={host} fix={fix} chat={chat} />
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
  // It is no longer this conversation's news when it was canceled, or when something newer took its place and the
  // conversation has newer work too.
  const later = (x: Deploy) => x.environment_id === envId && x.outcome === 'ready' && x.number > d.number
  const past = d.outcome === 'replaced' || status.deploys.some(later)
  const newer = (f: FixStatus) => {
    const its = deployOfFix(status, f)
    return its ? its.number > d.number : f.state !== 'failed'
  }
  if (!['ready', 'replaced'].includes(d.outcome) || (past && rest.some(newer))) return other
  const out = {
    deployment_id: d.id,
    number: d.number,
    environment_id: envId,
    fix: fix.about !== 'unpublished',
    commit: fix.commit,
  }
  return (
    <Live host={host} status={status} out={out} known={wasLive(d)} title={words(fix)[1]} chat={chat()}>
      {other}
    </Live>
  )
}

/** What a conversation with no work in hand put live last. The machine has it for good, by the conversation's session. */
function Before({ host, sessionId, at }: { host: Host; sessionId: string; at: unknown }) {
  const [read, setRead] = useState<{ sessionId: string; out: WentOut | null } | null>(null)
  useEffect(() => {
    let on = true
    host.iii
      .call<{ activity?: { went_out?: WentOut } } | null>('control-plane::activities::get', { activity_id: sessionId })
      .then((answer) => on && setRead({ sessionId, out: answer?.activity?.went_out ?? null }))
      // No control plane, or one that doesn't know the conversation: there is nothing to say.
      .catch(() => on && setRead({ sessionId, out: null }))
    return () => {
      on = false
    }
  }, [host, sessionId, at])
  const out = read?.sessionId === sessionId ? read.out : null
  return out ? <BeforeLive host={host} out={out} /> : null
}

function BeforeLive({ host, out }: { host: Host; out: WentOut }) {
  const status = useStatusSnapshot(host)
  return status ? (
    <Live host={host} status={status} out={out} title={out.fix ? 'The fix is live' : 'Your commits are live'} />
  ) : null
}

function FixInChat({ host, sessionId }: { host: Host; sessionId: string }) {
  const { fixes: said, read } = useFixes(host)
  const fixes = useOnMessage(host, said, read)
  const fix = fixOfChat(fixes, sessionId)
  const has = fix || fixes.some((f) => f.asked_in?.includes(sessionId))
  const before = <Before host={host} sessionId={sessionId} at={fixes} />
  return has ? <WithStatus host={host} fixes={fixes} fix={fix} sessionId={sessionId} before={before} /> : before
}

/** The status is read only by a conversation that has a fix, or asked for one. */
function WithStatus({
  host,
  fixes,
  fix,
  sessionId,
  before,
}: {
  host: Host
  fixes: readonly FixStatus[]
  fix: FixStatus | null
  sessionId: string
  before: ReactNode
}) {
  const status = useStatusSnapshot(host)
  if (!status) return null
  const asked = askedIn(fixes, sessionId, status).filter((f) => f !== fix)
  const works = fix ? [fix, ...asked] : asked
  return works.length ? (
    <Waits host={host} status={status} fixes={fixes} works={works} own={!!fix} before={before} />
  ) : (
    before
  )
}

export const fixInChat = (host: Host): SessionTurnSummaryRegistration => ({
  id: 'iii-cloud-fix',
  render: ({ sessionId }) => <FixInChat host={host} sessionId={sessionId} />,
})
