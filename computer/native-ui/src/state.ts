/**
 * What the app knows, shared by its pages: the open desktops, the latest
 * picture and the actions of each, who holds control, and the task it runs.
 * It lives as long as the app is open: nothing here is kept by the worker.
 */

import { type Accessor, batch, createMemo, createRoot, createSignal, iii, type Setter } from '@iii-dev/native-ui'
import { type ActDone, computer, type Desktop, type FrameChange, type Picture, type RunResult } from './api'
import { doneOf, namesOf, readable, typed } from './words'

/** When the app opened: actions from before are not known. */
export const openedAt = Date.now()

// ── The open desktops ───────────────────────────────────────────────────────

export const [desktops, setDesktops] = createSignal<Desktop[]>([])
export const [loaded, setLoaded] = createSignal(false)
export const [listError, setListError] = createSignal<string | null>(null)
/** The desktop on screen in the detail, null for the list alone. */
export const [selected, select] = createSignal<string | null>(null)

// The app lives as long as the VM: its shared memos are never disposed.
const names = createRoot(() => createMemo(() => namesOf(desktops())))
export const desktopOf = (id: string): Desktop | undefined => desktops().find((d) => d.id === id)
export const nameFor = (id: string): string => names().get(id) ?? 'Desktop'

let reading: Promise<void> | null = null
let again = false

/** Reads the list; a call while one is under way reads once more after it. */
export function refresh(): Promise<void> {
  if (reading) {
    again = true
    return reading
  }
  const one = async () => {
    try {
      const list = await computer.list()
      batch(() => {
        setDesktops(list)
        setListError(null)
        setLoaded(true)
        const open = selected()
        if (open && !list.some((d) => d.id === open)) select(null)
      })
      for (const id of [...feeds.keys()]) if (!list.some((d) => d.id === id)) feeds.delete(id)
    } catch (err) {
      setListError(readable(err))
    }
  }
  reading = (async () => {
    do {
      again = false
      await one()
    } while (again)
  })().finally(() => {
    reading = null
  })
  return reading
}

// ── What was done on each ───────────────────────────────────────────────────

/** `nothing`: the picture stayed the same after an action that should change it. */
export type Outcome = 'waiting' | 'changed' | 'nothing' | 'quiet' | 'unknown'

export interface Action {
  key: string
  session: string
  at: number
  title: string
  point: { x: number; y: number } | null
  /** The desktop's size then: it changes shape while someone is in control. */
  width: number
  height: number
  /** Done from this app, while the person held control. */
  mine: boolean
  expectsChange: boolean
  outcome: Outcome
  before: string | null
  after: string | null
}

/** How long a desktop has to show the effect of an action. */
export const EFFECT_MS = 1500
/** A change that comes this late still counts, when nothing else was done meanwhile. */
const LATE_MS = 6000
const MAX_ACTIONS = 80
/** Pictures are heavy: only the newest actions keep theirs. */
const MAX_PICTURED = 24
/** A new picture this shortly before an action was heard of is that action's effect: the two race each other here. */
const RACE_MS = 400
/** Pictures remembered between two effects; a video would fill the memory. */
const MAX_SEEN = 64
/** This many actions in a row that changed nothing: the agent is likely stuck. */
export const STUCK_AT = 3

export class Feed {
  readonly picture: Accessor<Picture | null>
  readonly actions: Accessor<Action[]>
  /** True while pictures arrive: without them, nothing is said about what changed. */
  readonly live: Accessor<boolean>
  readonly setLive: Setter<boolean>
  private readonly setPicture: Setter<Picture | null>
  private readonly setActions: Setter<Action[]>
  private next = 1
  private lastRead = 0
  private readTimer: ReturnType<typeof setTimeout> | null = null
  private busy = false
  /** The desktop's size in the newest picture; the list has the one it was opened with. */
  private size: { width: number; height: number } | null = null
  /** The pictures shown since the last effect: one that comes back (a caret that blinks) is not news. */
  private seen = new Set<string>()
  /** When a new picture came that no action was waiting for. */
  private newAt = 0

  constructor(readonly id: string) {
    ;[this.picture, this.setPicture] = createSignal<Picture | null>(null)
    ;[this.actions, this.setActions] = createSignal<Action[]>([])
    ;[this.live, this.setLive] = createSignal<boolean>(false)
  }

  /** `computer::act` answered: an action was done. */
  acted(done: ActDone): void {
    if (typeof done.detail !== 'string') return
    const { width, height } = this.size ?? desktopOf(this.id) ?? { width: 0, height: 0 }
    const what = doneOf(done.detail, width, height)
    // A pointer on its way or a finger that has not scrolled yet is not worth a line.
    if (what.title === 'Moved the pointer' || /^scroll \(0, 0\)/.test(done.detail)) return
    const key = `${this.id}-${this.next++}`
    const before = this.picture()?.src ?? null
    const action: Action = {
      key,
      session: this.id,
      at: Date.now(),
      title: what.title,
      point: what.at,
      width,
      height,
      mine: control()?.session === this.id,
      expectsChange: what.expectsChange,
      outcome: !this.live() || !before ? 'unknown' : Date.now() - this.newAt < RACE_MS ? 'changed' : 'waiting',
      before,
      after: null,
    }
    const [last] = this.actions()
    // Scrolling is one gesture of many calls, and typing on a phone one call a letter: one line while it goes on.
    if (last && last.mine === action.mine && action.at - last.at < 2000) {
      const title = joined(last.title, action.title)
      if (title) {
        this.patch(last.key, { at: action.at, title })
        return
      }
    }
    this.setActions((all) => trim([action, ...all]))
    if (action.outcome !== 'waiting') return
    setTimeout(() => {
      const now = this.actions().find((a) => a.key === key)
      if (now?.outcome === 'waiting') {
        this.patch(key, { outcome: now.expectsChange ? 'nothing' : 'quiet', after: now.before })
      }
    }, EFFECT_MS)
  }

  /** `computer::on-frame-changed`: the screen is not what it was. */
  changed(change: FrameChange, everyMs: number): void {
    if (change.change !== 'updated') return
    if (change.width > 0 && change.height > 0) this.size = { width: change.width, height: change.height }
    const [last] = this.actions()
    const now = Date.now()
    if (this.isNew(change)) {
      const late = last && (last.outcome === 'nothing' || last.outcome === 'quiet') && now - last.at < LATE_MS
      const waiting = this.actions().filter((a) => a.outcome === 'waiting')
      this.newAt = late || waiting.length ? 0 : now
      if (late || waiting.length) this.seen = new Set(change.fingerprint ? [change.fingerprint] : [])
      batch(() => {
        for (const a of waiting) this.patch(a.key, { outcome: 'changed' })
        if (late) this.patch(last.key, { outcome: 'changed', after: null })
      })
    }
    this.readSoon(last && now - last.at < LATE_MS ? Math.min(everyMs, 400) : everyMs)
  }

  private isNew(change: FrameChange): boolean {
    const print = change.fingerprint
    if (!print) return true
    if (this.seen.has(print)) return false
    if (this.seen.size >= MAX_SEEN) this.seen.clear()
    this.seen.add(print)
    return true
  }

  /** Reads the newest picture, at most once per `everyMs`. */
  readSoon(everyMs: number): void {
    if (this.readTimer !== null) return
    const wait = Math.max(0, this.lastRead + everyMs - Date.now())
    this.readTimer = setTimeout(() => {
      this.readTimer = null
      void this.read()
    }, wait)
  }

  async read(): Promise<void> {
    if (this.busy) return
    this.busy = true
    this.lastRead = Date.now()
    try {
      const shown = this.picture()
      const picture = await computer.frame(this.id, shown?.seq)
      if (!picture) return
      batch(() => {
        this.setPicture(picture)
        // What the desktop looks like after the actions that changed it.
        this.setActions((all) =>
          all.some((a) => a.outcome === 'changed' && !a.after)
            ? all.map((a) => (a.outcome === 'changed' && !a.after ? { ...a, after: picture.src } : a))
            : all,
        )
      })
    } catch {
      // The desktop may be closing; the list says so.
    } finally {
      this.busy = false
    }
  }

  stop(): void {
    if (this.readTimer !== null) clearTimeout(this.readTimer)
    this.readTimer = null
    this.seen.clear()
    this.newAt = 0
    this.setLive(false)
    // Nobody is watching: what the last ones did stays unknown.
    this.setActions((all) => all.map((a) => (a.outcome === 'waiting' ? { ...a, outcome: 'unknown' as const } : a)))
  }

  private patch(key: string, change: Partial<Action>): void {
    this.setActions((all) => all.map((a) => (a.key === key ? { ...a, ...change } : a)))
  }
}

/** The line that says both, when the second only goes on with the first. */
function joined(before: string, now: string): string | null {
  if (before === now && before.startsWith('Scrolled')) return before
  const [a, b] = [before, now].map((t) => /^Typed (\d+) character/.exec(t)?.[1])
  return a && b ? typed(Number(a) + Number(b)) : null
}

function trim(all: Action[]): Action[] {
  return all
    .slice(0, MAX_ACTIONS)
    .map((a, i) => (i >= MAX_PICTURED && (a.before || a.after) ? { ...a, before: null, after: null } : a))
}

const feeds = new Map<string, Feed>()

export function feedOf(id: string): Feed {
  let feed = feeds.get(id)
  if (!feed) {
    feed = new Feed(id)
    feeds.set(id, feed)
  }
  return feed
}

/** The agent's last actions in a row that changed nothing, newest first, when there are enough of them. */
export function stuckOn(actions: Action[]): Action[] | null {
  const row: Action[] = []
  for (const a of actions) {
    if (a.outcome === 'waiting' && row.length === 0) continue
    if (a.outcome !== 'nothing' || a.mine) break
    row.push(a)
  }
  return row.length >= STUCK_AT ? row : null
}

/** `3 clicks changed nothing`. */
export function stuckTitle(row: Action[]): string {
  const clicks = row.every((a) => /click/i.test(a.title))
  return `${row.length} ${clicks ? 'clicks' : 'actions'} changed nothing`
}

// ── Taking control ──────────────────────────────────────────────────────────

export interface Control {
  session: string
  token: string
  since: number
}

export const [control, setControl] = createSignal<Control | null>(null)
/** The desktop takes the shape of the view while in control. */
export const [fit, setFit] = createSignal(true)

/** The lease is a minute; one missed renewal is not the end of it. */
const RENEW_MS = 20_000
let renewal: ReturnType<typeof setInterval> | null = null

export async function takeControl(session: string): Promise<void> {
  const lease = await computer.take(session)
  if (!lease || typeof lease.token !== 'string') throw new Error('The computer worker gave no answer')
  setControl({ session, token: lease.token, since: Date.now() })
  if (renewal !== null) clearInterval(renewal)
  renewal = setInterval(() => void renew(), RENEW_MS)
}

async function renew(): Promise<void> {
  const c = control()
  if (!c) return
  try {
    const lease = await computer.take(c.session, c.token)
    // The old lease ran out while the app slept: the worker gave a new one.
    if (lease && typeof lease.token === 'string' && lease.token !== c.token && control()?.token === c.token) {
      setControl({ ...c, token: lease.token })
    }
  } catch (err) {
    if (control()?.token !== c.token) return
    const lost = /CONTROL_HELD|session/i.test(err instanceof Error ? err.message : '')
    if (!lost) return
    forget()
    iii.ui.toast('You are no longer in control', 'error')
  }
}

function forget(): void {
  if (renewal !== null) clearInterval(renewal)
  renewal = null
  setControl(null)
}

/** The agent can go on. The screen lets go at once; the worker's lease ends on its own if the call fails. */
export async function giveBack(): Promise<void> {
  const c = control()
  if (!c) return
  forget()
  try {
    await computer.release(c.session, c.token)
  } catch (err) {
    // A computer that was closed has nothing to give back.
    if (desktopOf(c.session)) iii.ui.toast(readable(err), 'error')
  }
}

// ── A task in one sentence ──────────────────────────────────────────────────

export interface Task {
  app: string
  goal: string
  inputs: Record<string, string>
  running: boolean
  steps: { title: string; ok: boolean }[]
  /** The field the task waits for. */
  asks: string | null
  /** How it ended, in words; null while it runs or waits. */
  end: { ok: boolean; text: string } | null
}

const [tasks, setTasks] = createSignal<ReadonlyMap<string, Task>>(new Map())
export const taskOf = (session: string): Task | undefined => tasks().get(session)

function putTask(session: string, task: Task | null): void {
  setTasks((all) => {
    const next = new Map(all)
    if (task) next.set(session, task)
    else next.delete(session)
    return next
  })
}

export const endTask = (session: string): void => putTask(session, null)

const ENDS: Record<string, string> = {
  done: 'Done, as far as the screen shows. Take a look to be sure.',
  blocked: 'It found no way to go on.',
  stalled: 'It stopped: its last steps changed nothing.',
  max_steps: 'It stopped after too many steps.',
  deadline: 'It ran out of time.',
  interrupted: 'It stopped because someone else used the computer.',
  judge_unavailable: 'No judge is running on this engine, so it cannot choose the steps.',
}

/** Starts the task, or goes on with it once a field was answered. */
export async function runTask(
  session: string,
  app: string,
  goal: string,
  inputs: Record<string, string>,
): Promise<void> {
  const earlier = taskOf(session)?.goal === goal ? (taskOf(session)?.steps ?? []) : []
  const base: Task = { app, goal, inputs, running: true, steps: earlier, asks: null, end: null }
  putTask(session, base)
  let next: Task
  try {
    next = { ...base, running: false, ...resultOf(await computer.run(session, app, goal, inputs), earlier) }
  } catch (err) {
    next = { ...base, running: false, end: { ok: false, text: readable(err) } }
  }
  // Ended by the person meanwhile: the answer is late.
  if (taskOf(session) === base) putTask(session, next)
}

function resultOf(r: RunResult, earlier: Task['steps']): Pick<Task, 'steps' | 'asks' | 'end'> {
  const steps = [
    ...earlier,
    ...(Array.isArray(r?.steps) ? r.steps : [])
      .filter((s) => s && s.operation !== 'WAIT')
      .map((s) => ({ title: stepTitle(s.operation, s.target), ok: !s.error && s.changed !== false })),
  ]
  const asks = r?.status === 'needs_text' && r.needs_text?.label ? unquote(r.needs_text.label) : null
  if (asks) return { steps, asks, end: null }
  const text = ENDS[r?.status] ?? 'It stopped.'
  const why =
    r?.status === 'blocked' && typeof r.reason === 'string' && !/confidence/.test(r.reason) ? ` ${r.reason}` : ''
  return { steps, asks: null, end: { ok: r?.status === 'done', text: text + why } }
}

const stepTitle = (operation: string, target?: string): string =>
  `${operation === 'TYPE_TEXT' ? 'Typed into' : 'Pressed'} ${target ? `“${unquote(target)}”` : 'something'}`

/** `text_field "Shelf"` is Shelf. */
function unquote(label: string): string {
  const m = /"(.*)"/.exec(label)
  return m?.[1] ?? label
}
