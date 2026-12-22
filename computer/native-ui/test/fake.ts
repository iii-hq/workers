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
  /** An answer of a function that comes only once this lets it: what it says is from when it was asked. */
  slow?: Record<string, Promise<unknown> | undefined>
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
  const looks: Record<string, number> = {}
  const answers: Record<string, (payload: Json, host: TestHost) => unknown> = {
    'computer::sessions::list': (_, host) => ({ sessions: world.sessions, now_ms: host.clock + (world.ahead ?? 0) }),
    'computer::journal::list': ({ since, within_ms, until, before, computer, limit }, host) => {
      const theirs = host.clock + (world.ahead ?? 0)
      const from = before ? world.acts.findIndex((a) => a.id === before) + 1 : 0
      const all = world.acts
        .slice(from)
        .filter(
          (a) =>
            Number(a.timestamp) >= Math.max(Number(since ?? 0), within_ms ? theirs - Number(within_ms) : 0) &&
            Number(a.timestamp) < Number(until ?? Infinity) &&
            (!computer || a.computer === computer),
        )
      const acts = world.keeps.enabled ? all.slice(0, Number(limit ?? 100)) : []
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
    'computer::sessions::hold': ({ session_id, seconds, holder }, host) => {
      const before = open(session_id).hold as Json | undefined
      const hold = Number(seconds)
        ? {
            since_ms: before && before.holder === holder ? before.since_ms : host.clock,
            until_ms: host.clock + Number(seconds) * 1000,
            holder,
          }
        : undefined
      if (hold || before?.holder === holder) change(session_id, { hold })
      return { hold }
    },
    'computer::act': ({ session_id }) => {
      open(session_id)
      return { ok: true, detail: 'done' }
    },
    'computer::run::status': ({ session_id }) => ({ run: world.tasks[String(session_id)] }),
    'computer::run::stop': ({ session_id }, host) => {
      const task = world.tasks[String(session_id)]
      if (task) {
        world.tasks[String(session_id)] = { ...task, stage: 'ended', status: 'interrupted', ended_ms: host.clock }
        change(session_id, { run: { ...ASKING, stage: 'ended', ended_ms: host.clock } })
      }
      return { ok: true, was_running: !!task }
    },
    'computer::run': ({ session_id, goal, app_name, inputs }, host) => {
      const run = { run: 'run-2', app: app_name ?? 'Tally', stage: 'running', started_ms: host.clock }
      const before = world.tasks[String(session_id)] ?? {}
      world.tasks[String(session_id)] = {
        ...run,
        app_name,
        goal,
        input_keys: [...new Set([...((before.input_keys ?? []) as string[]), ...Object.keys((inputs ?? {}) as Json)])],
        answerable: false,
      }
      change(session_id, { run })
      return { run: 'run-2', status: 'running', steps: [], elapsed_ms: 0, judge_requests: 0, tree: '' }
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
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'computer',
    now: NOW,
    ...options,
    env: { timeZone: SAO_PAULO, width: 390, height: 844, ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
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

export const visible = (host: TestHost, tag: string): boolean => host.findAll(tag).length > 0

/** A wait somebody else ends. */
export function gate(): { wait: Promise<unknown>; open: () => void } {
  let open = () => {}
  const wait = new Promise<void>((resolve) => {
    open = resolve
  })
  return { wait, open }
}
