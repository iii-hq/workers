/** The computer worker as the app sees it: Acme's computers, what was done on them, and its events. */
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { ACTS, ASKING, DESK, MAC, NOW, SANDBOX, SAO_PAULO, TASK } from './data'

type Json = Record<string, unknown>

export interface World {
  sessions: Json[]
  /** Newest first. */
  acts: Json[]
  keeps: Json
  /** What `computer::run::status` answers of a session. */
  tasks: Record<string, Json>
  /** A function that fails, and how. */
  broken: Record<string, HostError>
  os: string
  /** How far the worker's clock is ahead of the phone's. */
  ahead?: number
  /** The words of who has the wheel of a computer. Nobody is told them. */
  words?: Record<string, string>
  /** Why the worker refuses what is done on a picture: the screen left it. */
  left?: string
  /** An answer of a function that comes only once this lets it: what it says is from when it was asked. */
  slow?: Record<string, Promise<unknown> | undefined>
  /** Asks the worker what a host asks it by itself: what a finger does on a live screen. */
  ask?: (fn: string, payload: Json) => unknown
  /** Answers a start instead of opening one. */
  start?: (payload: Json) => unknown
}

export const KEEPS = { enabled: true, days: 7, picture_days: 0, picture_mb: 512 }

export function acme(more: Partial<World> = {}): World {
  return {
    sessions: [{ ...MAC, run: ASKING }, SANDBOX, DESK],
    acts: [...ACTS],
    keeps: { ...KEEPS },
    tasks: { c1: TASK },
    broken: {},
    os: 'macos',
    ...more,
  }
}

const PICTURE = Buffer.from('the picture of a screen')

const refuse = (code: string, message: string): never => {
  throw new HostError(code, message)
}

/** Somebody has the wheel of `id`: not this phone, unless `word` is its own. */
export const held = (world: World, id: string, since: number, word = 'somebody', seconds = 30): Json => {
  world.words = { ...world.words, [id]: word }
  return { hold: { since_ms: since, until_ms: since + seconds * 1000 } }
}

/** The app over `world`, at 14:26:08 on Friday 18 December 2026, in São Paulo. */
export async function app(world: World, options: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const open = (id: unknown): Json => {
    const found = world.sessions.find((s) => s.session_id === id)
    if (!found) throw new HostError('handler_error', `unknown session '${id}'`)
    return found
  }
  const change = (id: unknown, more: Json) => {
    open(id)
    world.sessions = world.sessions.map((s) => (s.session_id === id ? { ...s, ...more } : s))
  }
  /** Whoever has the wheel of a computer now: a hold ends by itself, and says so. */
  const holding = (s: Json, host: TestHost): { since_ms: number; until_ms: number } | undefined => {
    const hold = s.hold as { since_ms: number; until_ms: number } | undefined
    return hold && hold.until_ms > host.clock + (world.ahead ?? 0) ? hold : undefined
  }
  const told = (s: Json, holder: unknown, host: TestHost): Json => {
    const hold = holding(s, host)
    const { hold: _, ...rest } = s
    return hold ? { ...rest, hold: { ...hold, yours: world.words?.[String(s.session_id)] === holder } } : rest
  }
  const looks: Record<string, number> = {}
  const answers: Record<string, (payload: Json, host: TestHost) => unknown> = {
    'computer::sessions::list': ({ holder }, host) => ({
      sessions: world.sessions.map((s) => told(s, holder, host)),
      now_ms: host.clock + (world.ahead ?? 0),
    }),
    'computer::journal::list': ({ since, within_ms, until, before, after, computer, limit }, host) => {
      const theirs = host.clock + (world.ahead ?? 0)
      const at = (id: unknown) => world.acts.findIndex((a) => a.id === id)
      const all = world.acts
        .slice(before ? at(before) + 1 : 0, after ? at(after) : undefined)
        .filter(
          (a) =>
            Number(a.timestamp) >= Math.max(Number(since ?? 0), within_ms ? theirs - Number(within_ms) : 0) &&
            Number(a.timestamp) < Number(until ?? Infinity) &&
            (!computer || a.computer === computer),
        )
      const most = Number(limit ?? 100)
      const acts = !world.keeps.enabled ? [] : after ? all.slice(-most) : all.slice(0, most)
      return {
        acts,
        more: all.length > acts.length,
        computers: world.sessions
          .filter((s) => acts.some((a) => a.computer === s.computer))
          .map(({ screen, ...s }) => ({ ...s, ...(screen as Json) })),
        keeps: world.keeps,
        now_ms: theirs,
      }
    },
    'computer::journal::keep': (changes) => {
      if (changes.enabled === false) world.acts = []
      world.keeps = { ...world.keeps, ...changes }
      return world.keeps
    },
    'computer::journal::picture': ({ offset, length }) => ({
      data: PICTURE.subarray(Number(offset ?? 0), Number(offset ?? 0) + Number(length ?? 1 << 20)).toString('base64'),
      size: PICTURE.length,
      mime: 'image/jpeg',
    }),
    'computer::look': ({ session_id }, host) => {
      const { computer, screen } = open(session_id) as { computer: string; screen: Json }
      looks[computer] = (looks[computer] ?? 0) + 1
      return { picture: { id: `${computer}-look${looks[computer]}`, ...screen, timestamp: host.clock } }
    },
    'computer::displays': () => ({ displays: [], os: world.os }),
    'computer::sessions::start': (payload, host) => {
      if (world.start) return world.start(payload)
      const session = {
        ...(payload.native ? MAC : payload.image ? SANDBOX : DESK),
        session_id: 'c9',
        computer: 'c9-1',
        created_ms: host.clock,
        ...(payload.endpoint ? { endpoint: payload.endpoint } : {}),
      }
      world.sessions = [...world.sessions, session]
      return session
    },
    'computer::sessions::stop': ({ session_id }) => {
      open(session_id)
      world.sessions = world.sessions.filter((s) => s.session_id !== session_id)
      return { ok: true, was_running: true }
    },
    'computer::sessions::rename': ({ session_id, name }) => {
      change(session_id, { name: name || undefined })
      return { ok: true, name }
    },
    'computer::sessions::hold': ({ session_id, seconds, holder, renew }, host) => {
      if (typeof holder !== 'string' || !holder.trim()) refuse('invalid_input', 'the wheel needs a `holder`')
      const id = String(session_id)
      const before = holding(open(id), host)
      const theirs = !!before && world.words?.[id] === holder
      const clock = host.clock + (world.ahead ?? 0)
      const for_ms = Math.min(60, Math.max(1, Number(seconds))) * 1000
      if (!Number(seconds)) {
        if (theirs) change(id, { hold: undefined })
      } else if (theirs || !renew) {
        change(id, { hold: { since_ms: theirs ? before.since_ms : clock, until_ms: clock + for_ms } })
        world.words = { ...world.words, [id]: String(holder) }
      }
      return { hold: told(open(id), holder, host).hold }
    },
    'computer::resize': ({ session_id, width, height, holder }, host) => {
      const id = String(session_id)
      if (!holding(open(id), host)) refuse('invalid_input', 'nobody has the wheel of this computer')
      if (world.words?.[id] !== holder) refuse('busy', 'a person has the wheel of this computer')
      // Its own size without one; else the shape of the view, at least 784 on the shorter side.
      const scale = width ? Math.max(1, 784 / Math.min(Number(width), Number(height))) : 0
      const size = (v: unknown) => Math.round((Number(v) * scale) / 8) * 8
      const screen = scale ? { width: size(width), height: size(height) } : { width: 1280, height: 800 }
      if (open(id).resizable) change(id, { screen })
      return { ...(open(id).screen as Json), resized: open(id).resizable === true }
    },
    'computer::act': ({ session_id, holder, seen_frame }, host) => {
      const hold = holding(open(session_id), host)
      if (hold && world.words?.[String(session_id)] !== holder) {
        refuse('busy', 'a person has the wheel of this computer')
      }
      if (world.left && seen_frame !== undefined) refuse('screen_changed', world.left)
      return { ok: true, detail: 'done' }
    },
    'computer::run::status': ({ session_id }) => ({ run: world.tasks[String(session_id)] }),
    'computer::run::stop': ({ session_id, run }, host) => {
      const last = world.tasks[String(session_id)]
      const task = last && last.stage !== 'ended' && (run === undefined || last.run === run) ? last : null
      if (task) {
        world.tasks[String(session_id)] = { ...task, stage: 'ended', status: 'interrupted', ended_ms: host.clock }
        change(session_id, { run: { ...ASKING, stage: 'ended', ended_ms: host.clock } })
      }
      return { ok: true, was_running: !!task }
    },
    'computer::run': ({ session_id, goal, app_name, inputs, answers }, host) => {
      const last = world.tasks[String(session_id)]
      const waits = last?.stage === 'asking' && last.answerable === true
      if (answers !== undefined && !(waits && last.run === answers)) {
        refuse('invalid_input', 'that run no longer waits for an answer: start it again with all its inputs')
      }
      if (answers !== undefined && ((goal && goal !== last.goal) || (app_name && app_name !== last.app_name))) {
        refuse('invalid_input', 'an answer carries `inputs` only')
      }
      if (answers === undefined && !(goal && app_name)) refuse('invalid_input', 'a goal and an app are needed')
      if (holding(open(session_id), host)) refuse('busy', 'a person has the wheel of this computer')
      if (last?.stage === 'running') refuse('busy', 'a computer::run is already driving this session')
      if (waits && answers === undefined) refuse('busy', 'another task of this computer waits for a person’s answer')
      const from = answers === undefined ? {} : last
      const id = `run-${Number(String(last?.run ?? 'run-1').replace(/\D/g, '')) + 1}`
      const run = { run: id, app: app_name ?? from.app ?? 'Tally', stage: 'running', started_ms: host.clock }
      world.tasks[String(session_id)] = {
        ...run,
        app_name: app_name ?? from.app_name,
        goal: goal || from.goal,
        input_keys: [...new Set([...((from.input_keys ?? []) as string[]), ...Object.keys((inputs ?? {}) as Json)])],
        answerable: false,
        asks_secret: false,
      }
      change(session_id, { run })
      return { run: id, status: 'running', steps: [], elapsed_ms: 0, judge_requests: 0, tree: '' }
    },
  }
  const calls = Object.fromEntries(
    Object.entries(answers).map(([fn, answer]) => [
      fn,
      (payload: unknown, host: TestHost) => {
        if (world.broken[fn]) throw world.broken[fn]
        const said = JSON.parse(JSON.stringify(answer(payload as Json, host) ?? null))
        const wait = world.slow?.[fn]
        return wait ? wait.then(() => said) : said
      },
    ]),
  )
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'computer',
    now: NOW,
    ...options,
    env: { timeZone: SAO_PAULO, width: 390, height: 844, ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
  world.ask = (fn, payload) => answers[fn](payload, host)
  return host
}

/** What the host sends for a finger on the live screen `tag`, as the app's `wire` says. */
export function finger(host: TestHost, tag: string, does: string, values: Json): { fn: string; payload: Json } {
  const { input } = host.prop(tag, 'wire') as { input: Json }
  const filled = JSON.parse(JSON.stringify(input[does]), (_, value) =>
    typeof value === 'string' && value.startsWith('$') ? values[value.slice(1)] : value,
  )
  return { fn: String(input.fn), payload: filled }
}

/** What the host asks for once the picture has `w` × `h` points, or null when the app wants no shape. */
export function shaping(host: TestHost, tag: string, w: number, h: number): { fn: string; payload: Json } | null {
  const { resize } = host.prop(tag, 'wire') as { resize?: Json }
  if (!resize) return null
  const values: Json = { session: host.prop(tag, 'session'), w, h }
  const filled = JSON.parse(JSON.stringify(resize.args), (_, value) =>
    typeof value === 'string' && value.startsWith('$') ? values[value.slice(1)] : value,
  )
  return { fn: String(resize.fn), payload: filled }
}

/** Something is done: the worker's journal has it, and its event says it. */
export async function acts(host: TestHost, world: World, act: Json): Promise<void> {
  world.acts = [act, ...world.acts.filter((a) => a.id !== act.id)]
  await host.emitObserved('computer::on-acted', act as never)
}

/** A computer changes and says so. */
export async function changes(host: TestHost, world: World, id: string, more: Json, what = 'hold'): Promise<void> {
  world.sessions = world.sessions.map((s) => (s.session_id === id ? { ...s, ...more } : s))
  await host.emitObserved('computer::on-session-changed', { session_id: id, what } as never)
  await host.tick(100)
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'label', 'badge', 'error']) {
      const value = node.props?.[name]
      if (typeof value === 'string' && value) out.push(value)
    }
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out
}

/** The calls of a function, newest last. */
export const called = (host: TestHost, fn: string): Json[] =>
  host.requests
    .filter((r) => r.method === 'call' && (r.args.fn ?? r.args.functionId) === fn)
    .map((r) => r.args.payload as Json)

/** Whether a person sees it: it is there, and nothing it is in is hidden. */
export function visible(host: TestHost, tag: string): boolean {
  const hidden = new Set<number>()
  const walk = (node: ReturnType<TestHost['find']> | null, under: boolean) => {
    if (!node) return
    const off = under || node.props?.visible === false
    if (off) hidden.add(node.id)
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child, off)
  }
  walk(host.tree(), false)
  return host.findAll(tag).some((node) => !hidden.has(node.id) && node.props?.visible !== false)
}

/** A wait somebody else ends. */
export function gate(): { wait: Promise<unknown>; open: () => void } {
  let open = () => {}
  const wait = new Promise<void>((resolve) => {
    open = resolve
  })
  return { wait, open }
}
