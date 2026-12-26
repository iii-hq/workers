// The fixes asked for while another agent is on this environment (D-120, D-121): one goes at a time, and each of the
// others waits its turn. What is ready stays the person's to put live while the next one works on top of it, and once
// that one is ready too it takes both. The worker keeps the line; this page draws it: what is ready, the one in front,
// those behind it, and the way to what makes it move. A fix that is over is said in it for a day, when nothing was left
// to fix.
import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Bot, Clock, MessageSquare } from '@iii-workers/icons'
import { type ReactNode, useCallback, useContext, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useLaunch } from './asked'
import { sameCommit } from './commits'
import type { FixWaits } from './fixWaits'
import { canOpenChat, isMissingFunction, openChatFor, openUnsent } from './handoff'
import { useActions } from './hub'
import { MarkIcon } from './marks'
import { MiniState, useOthersFix } from './miniState'
import { activeSameKind, cameOf, EVENTS_FN, fixingThis, plainMessage, plural, unsent, workerError } from './model'
import { ErrorPanel, Notice } from './parts'
import type { ChangeEvent, Deploy, Status, WaitsFor, WorkerError } from './types'

const READ = 'iii-cloud::project::status'

export type FixFile = {
  file: string
  /** Lines. Absent: the file isn't text. */
  added?: number
  removed?: number
  is?: 'new' | 'deleted'
}
export type FixChange = {
  /** The agent's words. Absent: it said nothing of these files. */
  what?: string
  files: FixFile[]
  /** `seen`: this machine saw the test pass. `said`: only the agent says so. Absent: nobody said. */
  tested?: string
  /** What the fix is about, where it isn't the first of them. */
  main?: boolean
  /** Not as it was when the person last wrote to its agent. */
  after_message?: boolean
  /** The person's own commits changed these files, and the agent didn't. */
  yours?: boolean
}

/** An entry of `fixes`, as much of it as is read here. */
export type FixStatus = {
  handoff_id: string
  session_id: string
  environment_id: string
  deployment_id: string | null
  /** The number of the deployment it fixes; absent from an older worker. */
  deployment_number?: number | null
  /** The worker of the app it is about, when it was asked for one. */
  worker?: string | null
  /** `unpublished`: no failure, but what the person has goes live, with `takes` of their commits (none: absent). */
  about?: string
  takes?: number
  state: 'starting' | 'working' | 'asking' | 'ready' | 'failed' | 'stopped'
  why: string | null
  /** Absent: it is its turn, it goes, or it is over. */
  waits_for?: WaitsFor | null
  files?: number
  /** The commit that is checked, with `ready`, and its check. */
  commit?: string | null
  check_id?: string | null
  /** When that commit last passed. */
  checked_at?: string | null
  pull_url?: string | null
  /** The one its deploy merges. None where it isn't production. */
  pull_request?: number | null
  /** What it changed, the main one first, or what is new since the person wrote. Absent from an older worker. */
  changes?: FixChange[]
  /** The files that aren't in `changes`. */
  more_files?: number
  /** With `working`: it was ready, and its agent is on what the person wrote since. `changes` are of what was ready. */
  on_message?: boolean
  /** With `ready`: it is not what it was when the person last wrote about it, or it is the same. */
  after_message?: string | null
  /** What was ready then and isn't in it any more. */
  taken_out?: FixChange[]
  /** The deployment that has it, once it was put up: also while its agent answers something else, and it isn't `ready`. */
  deployed?: string | null
  /** The fix that has this one's commits: that one's deploy puts both live. */
  goes_with?: string | null
  /** With `failed`, `why: already_fixed`: the ready fix that fixes this failure too. */
  fixed_by?: { handoff_id: string; about: string } | null
  /** The fixes that go live with this one. */
  carries?: string[]
  /** The conversations it was asked for in, other than its own. Absent: none, or an older worker. */
  asked_in?: string[]
}

type One = { id: string; deploy: string | null; number: number | null; worker?: string | null }
export type FixLine = {
  /** The one that waits for the person to deploy it, beside others. `also`: what goes live with it, "Fix #41". */
  ready: (One & { files: number; also: string }) | null
  /** Those that `ready` puts right too. `none`: nothing of its own was left to do, `ready` already fixes it. */
  carried: (One & { none?: boolean })[]
  /**
   * The one the others wait for, that goes on after what is ready, or that asks; null when there is none. `at`: what it
   * is at. `ends`: it is a fix, and asks: the person may end it.
   */
  front:
    | (One & { chat: string | null; at: string; asks: boolean; ends: boolean; failed: boolean; draft: boolean })
    | null
  waiting: (One & { position: number })[]
  /** Those that left by themselves: nothing was left to fix. `live`: the deployment that serves since. */
  left: (One & { live: number | null })[]
  /** The deployments whose fix ended without fixing them. */
  tried: string[]
}
export const EMPTY: FixLine = { ready: null, carried: [], front: null, waiting: [], left: [], tried: [] }

const DAY = 86_400_000
/** Something newer is live. */
const LIVE_SINCE = ['already_fixed', 'live_again']
const GONE = [...LIVE_SINCE, 'not_failed', 'not_found']
/** Its turn came and it can't start: the machine tries again by itself. */
export const NOT_YET: Record<string, string> = {
  not_connected: "Can't start: this machine is signed out of iii cloud",
  needs_browser_sign_in: "Can't start: this machine is signed out of iii cloud",
  no_default_model: "Can't start: no model is set up",
  chat_not_started: "Can't start yet: its chat didn't open",
}

/** Its agent changed nothing, because the ready fix it began over fixes this one too. */
const isFixed = (f: FixStatus) => f.state === 'failed' && f.why === 'already_fixed'

/** "Fix #42", "Fix for api", or what is said of one whose deployment this page doesn't know. */
export const fixName = (one: Pick<One, 'number' | 'worker'>, other = 'Another fix') =>
  one.number ? `Fix #${one.number}` : one.worker ? `Fix for ${one.worker}` : other
const TH: Record<string, string> = { one: 'st', two: 'nd', few: 'rd' }
const nth = (n: number) => `${n}${TH[new Intl.PluralRules('en', { type: 'ordinal' }).select(n)] ?? 'th'}`
/** "Next in line", "2nd in line". */
export const turnWord = (position: number) => (position === 1 ? 'Next in line' : `${nth(position)} in line`)

/**
 * The line of an environment, from what the worker says of its fixes and the deployments this page knows. `commit`: the
 * one that waits in Needs you. The list keeps `ready` of a fix that went live, so a ready one is said only while it waits.
 */
export function lineOf(
  fixes: readonly FixStatus[],
  s: Pick<Status, 'deploys' | 'agent'>,
  envId: string,
  now: number,
  commit?: string | null,
): FixLine {
  const here = fixes.filter((f) => f.environment_id === envId)
  const known = (id: string | null) => s.deploys.find((d) => d.id === id)
  const one = (f: FixStatus): One => ({
    id: f.handoff_id,
    deploy: f.deployment_id,
    number: f.deployment_number ?? known(f.deployment_id)?.number ?? null,
    worker: f.worker,
  })
  const waits = here
    .flatMap((f) => (f.waits_for ? [{ f, on: f.waits_for }] : []))
    .sort((a, b) => a.on.position - b.on.position)
  const left = here
    .filter((f) => f.state === 'stopped' && GONE.includes(f.why ?? ''))
    .flatMap((f) => {
      const d = known(f.deployment_id)
      if (!d || now - Date.parse(d.finished_at ?? d.created_at) > DAY) return []
      const live = s.deploys
        .filter((x) => x.environment_id === envId && x.outcome === 'ready' && x.number > d.number)
        .sort((a, b) => b.number - a.number)[0]
      return [{ ...one(f), live: LIVE_SINCE.includes(f.why ?? '') ? (live?.number ?? null) : null }]
    })
  const up = commit ? here.find((f) => f.state === 'ready' && f.commit && sameCommit(f.commit, commit)) : undefined
  const along = here.filter((f) => up && f.goes_with === up.handoff_id).map(one)
  const same = here.filter((f) => up && isFixed(f) && f.fixed_by?.handoff_id === up.handoff_id)
  const carried = [...along, ...same.map((f) => ({ ...one(f), none: true }))]
  const ready = up
    ? {
        ...one(up),
        files: up.files ?? 0,
        also: along.length === 1 ? fixName(along[0]) : along.length ? `${along.length} more` : '',
      }
    : null
  const on = waits[0]?.on
  // Nobody waits: the one that goes on after what is ready, or that couldn't.
  const goesOn = (f: FixStatus) => ['starting', 'working', 'asking', 'failed'].includes(f.state) && !isFixed(f)
  // One that asks is said by itself too: the way to end it is there.
  const next = here.find((f) => (up || f.state === 'asking') && !f.waits_for && goesOn(f))
  const first = on ? here.find((f) => f.handoff_id === on.handoff_id) : next
  const id = on?.handoff_id ?? next?.handoff_id
  const tried = here
    .filter((f) => f.state === 'failed' && !isFixed(f) && !NOT_YET[f.why ?? ''])
    .flatMap((f) => f.deployment_id ?? [])
  const waiting = waits.map(({ f, on: w }) => ({ ...one(f), position: w.position }))
  // Until the next one begins, the others wait for the fix that has just ended: it has its row already.
  const has = [up?.handoff_id, ...carried.map((f) => f.id)]
  if (!id || has.includes(id)) return { ...EMPTY, ready, carried, waiting, left, tried }
  const asks = on ? on.asks : first?.state === 'asking'
  const cant = first?.state === 'failed' ? NOT_YET[first.why ?? ''] : undefined
  const failed = first?.state === 'failed' && !cant
  return {
    ready,
    carried,
    front: {
      ...(first ? one(first) : { id, deploy: null, number: on?.deployment_number ?? null }),
      chat: first?.session_id || (s.agent?.handoff_id === id ? s.agent.session_id : null) || null,
      at: asks
        ? 'Asks you'
        : (cant ??
          (failed ? "Couldn't fix it" : ready ? `Working, on top of ${fixName(ready, 'that one')}` : 'Working')),
      asks,
      ends: first?.state === 'asking',
      failed,
      draft: !!on?.draft,
    },
    waiting,
    left,
    tried,
  }
}

/** What Needs you says of the fix, by its deployment. Its button says already how many go live. */
export function namedFix(fix: FixWaits | null, line: Pick<FixLine, 'ready'>): FixWaits | null {
  const { ready } = line
  if (!fix || !ready) return fix
  return {
    ...fix,
    title: fix.title.replace(/^Fix ready/, `${fixName(ready, 'Fix')} ready`),
    detail: ready.also ? `With ${ready.also}. ${fix.detail}` : fix.detail,
  }
}

/** The fixes this machine knows, of every folder, read again when the worker says they changed and when `at` does. */
export function useFixes(host: Host, at = '') {
  const [fixes, setFixes] = useState<FixStatus[]>([])
  const [problem, setProblem] = useState<WorkerError | null>(null)
  const read = useCallback(
    () =>
      host.iii
        // The fixes are of every folder; each folder asked for would have its projects read too.
        .call<{ fixes?: FixStatus[] }>(READ, { folders: [] })
        .then((answer) => {
          setFixes(answer?.fixes ?? [])
          setProblem(null)
        })
        // An older worker has no line. What else goes wrong is said, beside what was read before.
        .catch((e) => setProblem(isMissingFunction(e) ? null : workerError(e, errorCode(e), errorMessage(e)))),
    [host],
  )
  useEffect(() => void read(), [at, read])
  const fn = `${EVENTS_FN}-line-${useId()}`
  useEffect(() => {
    const off = host.iii.on<ChangeEvent>(fn, () => void read())
    const unobserve = host.iii.observe(
      { function_id: 'iii-cloud::on-change', filters: { 'input.kind': { $in: ['queue', 'agent'] } } },
      `${fn}::${host.iii.browserId}`,
    )
    return () => {
      unobserve()
      off()
    }
  }, [host, fn, read])
  return { fixes, problem, read }
}

/** An entry of a chat is the person's: what a worker or the harness writes there has an origin that says so. */
const isTheirs = (origin?: Record<string, unknown> | null) => !origin || 'person_text' in origin

type Heard = { session_id: string; status?: string; origin?: Record<string, unknown> | null }

/**
 * `fixes`, with the ready one whose agent the person has just written to as the machine will say it a moment later:
 * nothing offers its deploy from the message on (D-331). That ends when the machine says it, or, of a message it had
 * nothing to say of, with the turn. `read` reads the fixes again.
 */
export function useOnMessage(host: Host, fixes: readonly FixStatus[], read: () => unknown): FixStatus[] {
  const [wrote, setWrote] = useState<ReadonlyMap<string, 'on' | 'over'>>(new Map())
  const fn = `${EVENTS_FN}-wrote-${useId()}`
  const latest = useRef(read)
  latest.current = read
  const chats = [...new Set(fixes.filter((f) => f.state === 'ready' && !f.deployed).map((f) => f.session_id))]
  const known = useRef(chats)
  known.current = chats
  const waits = useRef(wrote)
  waits.current = wrote
  const listens = JSON.stringify(chats.sort())
  useEffect(() => {
    const sessions = JSON.parse(listens) as string[]
    if (!sessions.length) return
    const timers = new Map<string, ReturnType<typeof setTimeout>>()
    const over = (session: string) => {
      clearTimeout(timers.get(session))
      setWrote((now) => (now.has(session) ? new Map(now).set(session, 'over') : now))
      void latest.current()
    }
    const offs = [
      host.iii.on<Heard>(`${fn}-said`, (e) => {
        if (!known.current.includes(e?.session_id) || !isTheirs(e.origin)) return
        setWrote((now) => new Map(now).set(e.session_id, 'on'))
        // An event may be lost: the button doesn't stay away for that.
        clearTimeout(timers.get(e.session_id))
        timers.set(
          e.session_id,
          setTimeout(() => over(e.session_id), 60_000),
        )
      }),
      host.iii.on<Heard>(`${fn}-turn`, (e) => {
        if (e && e.status !== 'working' && waits.current.has(e.session_id)) over(e.session_id)
      }),
      host.iii.observe(
        {
          function_id: 'session::on-message-added',
          filters: { 'input.session_id': { $in: sessions }, 'input.message.role': { $in: ['user'] } },
        },
        `${fn}-said::${host.iii.browserId}`,
      ),
      host.iii.observe(
        { function_id: 'session::on-status-changed', filters: { 'input.session_id': { $in: sessions } } },
        `${fn}-turn::${host.iii.browserId}`,
      ),
    ]
    return () => {
      for (const off of offs) off()
      for (const timer of timers.values()) clearTimeout(timer)
    }
  }, [host, fn, listens])
  // Each read says what became of the message.
  useEffect(() => {
    setWrote((now) => {
      const left = [...now].filter(([session, is]) => is === 'on' && known.current.includes(session))
      return left.length === now.size ? now : new Map(left)
    })
  }, [fixes])
  return useMemo(
    () =>
      fixes.map((f) =>
        f.state === 'ready' && !f.deployed && wrote.has(f.session_id) ? { ...f, on_message: true } : f,
      ),
    [fixes, wrote],
  )
}

/** The line of `envId`, read again when a deployment or a press may have moved it too. */
export function useFixLine(host: Host, status: Status, envId: string, commit?: string | null) {
  const launch = useLaunch()
  const newest = status.deploys.find((d) => d.environment_id === envId)
  const { fixes, problem, read } = useFixes(
    host,
    `${status.agent?.handoff_id}:${status.agent?.state}:${newest?.id}:${newest?.outcome}:${status.refreshed_at}:${JSON.stringify(launch)}:${commit}`,
  )
  return useMemo(
    () => ({ ...lineOf(fixes, status, envId, Date.now(), commit), read, problem }),
    [fixes, status, envId, commit, read, problem],
  )
}

/** The turn of `deploy`'s fix, while it waits. */
export const useTurn = (deploy: string | undefined) =>
  useContext(MiniState).line.waiting.find((f) => !!deploy && f.deploy === deploy)

/** `deploy`'s fix ended without fixing it: pressed again, another one begins. */
export const useTried = (deploy: string | undefined) => useContext(MiniState).line.tried.some((id) => id === deploy)

/** `deploy`'s fix left the line by itself: there is nothing to press again. */
export const useNothingLeft = (deploy: string | undefined) =>
  useContext(MiniState).line.left.some((f) => !!deploy && f.deploy === deploy)

/** Nobody fixes `deploy` yet, and something else comes first here: a fix of another one, ready or at work. */
export function useUnfixed(status: Status, deploy: Deploy | null | undefined): boolean {
  const { line, fix } = useContext(MiniState)
  const others = useOthersFix(deploy)
  if (!deploy || cameOf(status, deploy) || fixingThis(status, deploy)) return false
  const { front, waiting, carried, left } = line
  const own = [...waiting, ...carried, ...left, ...(front && !front.failed ? [front] : [])]
  if (own.some((f) => f.deploy === deploy.id)) return false
  return fix ? others : activeSameKind(status, 'deploy_fix') || activeSameKind(status, 'live_fix')
}

/** The way from `deploy`'s page to the fix that takes its own live with it. */
export function GoesWithButton({ deploy }: { deploy: Deploy }) {
  const { line, go } = useContext(MiniState)
  const to = line.ready
  if (!to?.deploy || !line.carried.some((f) => f.deploy === deploy.id)) return null
  const id = to.deploy
  return (
    <Button variant="primary" onClick={() => go({ at: 'deploy', env: deploy.environment_id, deploy: id })}>
      {to.number ? `Open #${to.number}` : `Open ${fixName(to, 'the fix')}`}
    </Button>
  )
}
/** `deploy`'s fix goes live with another one, or that one is its fix. */
export const useGoesWith = (deploy: string | undefined) =>
  useContext(MiniState).line.carried.some((f) => !!deploy && f.deploy === deploy)

/** One fix of the line: its number in a tile (a clock or a bot when it has none), its state, and its one button. */
function Row({
  look,
  here,
  one,
  title,
  sub,
  act,
}: {
  look: 'ready' | 'with' | 'work' | 'asks' | 'draft' | 'failed' | 'wait' | 'left'
  here?: boolean
  one: Pick<One, 'number'>
  title: string
  sub: string
  act?: ReactNode
}) {
  return (
    <li className="iii-cloud-line-row" data-look={look} data-here={here ? '' : undefined}>
      <span className="iii-cloud-line-tile" aria-hidden>
        {look === 'draft' ? (
          <MessageSquare />
        ) : one.number ? (
          `#${one.number}`
        ) : look === 'wait' || look === 'left' ? (
          <Clock />
        ) : (
          <Bot />
        )}
        {look === 'asks' || look === 'draft' ? <i>{look === 'asks' ? '?' : '!'}</i> : null}
        {['asks', 'draft', 'wait'].includes(look) ? null : (
          <MarkIcon mark={look === 'work' ? 'work' : look === 'failed' ? 'bad' : 'ok'} size="sm" decorative />
        )}
      </span>
      {/* The buttons go under the words where both do not fit. */}
      <span className="iii-cloud-line-main">
        <span className="iii-cloud-line-text">
          <b>{title}</b>
          <span>{sub}</span>
        </span>
        {act}
      </span>
    </li>
  )
}

/** The line itself, under what the page says of the agent. Nothing waits and nothing left it: nothing is drawn. */
export function FixLineCard({
  host,
  status,
  here,
}: {
  host: Host
  status: Status
  /** The deployment of the page it is on: its fix stands out. */
  here?: string
}) {
  const { line, fix } = useContext(MiniState)
  const { busy, error, call } = useActions(host)
  const box = useRef<HTMLElement>(null)
  const { ready, carried, front, waiting, left, read, problem } = line
  // One that is ready alone is the page's own news, but on the page of another deployment.
  const elsewhere = !!ready && !!here && ready.deploy !== here
  const lost = problem ? (
    <Notice
      variant="warn"
      headline="Couldn't read the fixes in line"
      detail={plainMessage(problem)}
      action={
        <Button size="sm" variant="secondary" onClick={() => void read()}>
          Try again
        </Button>
      }
    />
  ) : null
  const alone = !waiting.length && !left.length && !carried.length && !(front && (ready || front.ends))
  if (alone && !elsewhere) return lost
  const chat = front?.chat && canOpenChat(host) ? front.chat : null
  const draft = !!front?.draft
  const name = front ? (draft ? 'Your unsent message' : fixName(front, 'Your agent')) : ''
  // Every page of the environment has its button already, but the one of another deployment.
  const press = elsewhere && !carried.some((f) => f.deploy === here) ? fix?.next : null
  const cancel = (f: One, label: string) => (
    <Button
      size="sm"
      variant="ghost"
      aria-label={`Cancel ${fixName(f, 'this fix')}`}
      disabled={busy === f.id}
      onClick={() =>
        void call(f.id, 'iii-cloud::handoff::stop', { id: f.id, waiting: true }).then(async () => {
          await read()
          // Its button is gone with it.
          box.current?.focus()
        })
      }
    >
      {label}
    </Button>
  )
  return (
    <section ref={box} className="iii-cloud-line" aria-label="Fixes in line" tabIndex={-1}>
      <ol>
        {ready ? (
          <Row
            look="ready"
            here={ready.deploy === here}
            one={ready}
            title={fixName(ready, 'Your fix')}
            sub={
              fix && !fix.deploys
                ? fix.detail
                : `Ready${ready.also ? `, with ${ready.also}` : ''}${ready.files ? ` · ${plural(ready.files, 'file')}` : ''}`
            }
            act={
              press ? (
                <Button
                  size="sm"
                  // The page's own button is the first one, unless it only says that the agent is on it.
                  variant={front && !front.failed ? 'primary' : 'secondary'}
                  disabled={press.busy}
                  onClick={press.run}
                >
                  {press.label}
                </Button>
              ) : null
            }
          />
        ) : null}
        {ready
          ? carried.map((f) => (
              <Row
                key={f.id}
                look="with"
                here={!!here && f.deploy === here}
                one={f}
                title={fixName(f)}
                sub={
                  f.none ? `${fixName(ready, 'That one')} already fixes it` : `Goes with ${fixName(ready, 'that one')}`
                }
              />
            ))
          : null}
        {front ? (
          <Row
            look={draft ? 'draft' : front.asks ? 'asks' : front.failed ? 'failed' : 'work'}
            here={!!here && front.deploy === here}
            one={front}
            title={name}
            sub={draft ? 'The line waits for it' : front.at}
            act={
              draft ? (
                unsent(status.agent) && status.agent?.handoff_id === front.id ? (
                  <Button size="sm" variant="secondary" onClick={() => void openUnsent(host, status)}>
                    Open chat
                  </Button>
                ) : null
              ) : (
                <span className="iii-cloud-line-acts">
                  {chat ? (
                    <Button size="sm" variant="secondary" onClick={() => openChatFor(host, chat)}>
                      {front.asks ? `Answer${front.number ? ` ${name}` : ''}` : 'Open chat'}
                    </Button>
                  ) : null}
                  {front.ends ? cancel(front, 'Cancel fix') : null}
                </span>
              )
            }
          />
        ) : null}
        {waiting.map((f) => (
          <Row
            key={f.id}
            look="wait"
            here={!!here && f.deploy === here}
            one={f}
            title={fixName(f)}
            sub={turnWord(f.position)}
            act={cancel(f, 'Cancel')}
          />
        ))}
        {left.map((f) => (
          <Row
            key={f.id}
            look="left"
            one={f}
            title={`${fixName(f)} left the line`}
            sub={f.live ? `Live again since #${f.live}: nothing left to fix` : 'Nothing left to fix'}
          />
        ))}
      </ol>
      <span className="iii-cloud-sr" role="status">
        {ready && (front || carried.length || waiting.length)
          ? `${fixName(ready, 'Your fix')} is ready${ready.also ? `, with ${ready.also}` : ''}. `
          : ''}
        {front && waiting.length
          ? `${waiting.length === 1 ? `${fixName(waiting[0])} waits` : `${waiting.length} fixes wait`} for ${draft ? 'your unsent message' : front.number ? name : 'your agent'}${front.asks ? ', which asks you' : ''}.`
          : ''}
      </span>
      {error ? <ErrorPanel error={error} /> : null}
      {lost}
    </section>
  )
}
