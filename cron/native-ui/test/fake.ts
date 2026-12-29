/** The cron worker as the app sees it: its answers over Acme's schedules, and its events. */
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { MINUTE } from '../src/model/time'
import { ALL, at, clockOf, firesAnswer, firesOf, JOBS, type Job, NOW, rows, SAO_PAULO } from './data'

type Json = Record<string, unknown>

export interface Cron {
  /** The schedules there are, by the id of `JOBS` or the one they were made under. */
  ids: string[]
  /** The ones that were made here: each fires as `digest` does. */
  saved: Record<string, Job>
  store: 'ready' | 'starting' | 'none'
  durable: boolean
  /** Over a schedule's row. */
  over: Record<string, Json>
  /** What happened to a schedule's fires and did not go well. */
  marks: Record<string, Json[]>
  /** A schedule's runs, newest first. */
  runs: Record<string, Json>
  /** A function that fails, and how. */
  broken: Record<string, HostError>
  /** The functions whose next call is done, and whose answer does not come back. */
  lost: Set<string>
  clashes: (expression: string) => Json[]
  /** What each id a create was asked with asked for. */
  made: Record<string, string>
  /** What `cron::schedules::agents` answers. */
  agents: Json
}

/** What an agent can run as on Acme's engine. */
export const AGENTS: Json = {
  profiles: [{ id: 'ops', name: 'Ops', description: 'Keeps things up', model: 'm-2' }],
  models: [
    { id: 'm-1', name: 'Acme One', provider: 'acme-ai' },
    { id: 'm-2', name: 'Acme Two', provider: 'acme-ai' },
  ],
  harness: true,
}

const FIELDS = new Set([
  'id',
  'name',
  'expression',
  'timezone',
  'target',
  'enabled',
  'missed',
  'overlap',
  'timeout_ms',
  'max_fires',
  'expires_at',
  'created_by',
  'viewer_timezone',
  'revision',
])

/** What the worker refuses of a create or an update, before anything is written (cron's definition.rs). */
function check(fields: Json, whole: boolean): void {
  const unknown = Object.keys(fields).find((k) => !FIELDS.has(k))
  if (unknown) throw new HostError('INVALID_SCHEDULE', `a schedule has no field '${unknown}'`)
  if (whole) {
    for (const k of ['name', 'expression', 'target'])
      if (fields[k] === undefined) throw new HostError('INVALID_SCHEDULE', `missing field \`${k}\``)
  }
  const target = fields.target as Json | undefined
  if (target === undefined) return
  const agent = target.agent as Json | undefined
  if (!agent) {
    if (typeof target.function_id !== 'string' || !target.function_id.trim())
      throw new HostError('INVALID_TARGET', 'target.function_id must name the function to call')
    return
  }
  if (typeof agent.prompt !== 'string' || !agent.prompt.trim())
    throw new HostError('INVALID_TARGET', 'target.agent.prompt must say what the agent should do')
  const elsewhere = agent.harness && agent.harness !== 'iii'
  if (!agent.session_id && !agent.model && !agent.profile && !elsewhere)
    throw new HostError('INVALID_TARGET', 'a new chat needs target.agent.model, or a profile that names one')
}

/** 48 runs of fifteen minutes up to 14:15; the one of 11:30 hung for 30 s. */
export const INVENTORY_RUNS: Json = {
  totals: { ok: 47, failed: 1, blocked: 0, interrupted: 0, skipped: 0, missed: 0 },
  runs: Array.from({ length: 48 }, (_, i) => {
    const scheduled = at(0, 14, 15) - i * 15 * MINUTE
    const bad = scheduled === at(0, 11, 30)
    return {
      id: `run${i}`.padEnd(32, '0'),
      status: bad ? 'failed' : 'ok',
      scheduled_at: scheduled,
      started_at: scheduled + 60,
      took_ms: bad ? 30_000 : 1200,
      ...(bad ? { error: 'warehouse-api sent no reply' } : {}),
    }
  }),
}
export const FAILED = `run${11}`.padEnd(32, '0')

export function cron(more: Partial<Cron> = {}): Cron {
  return {
    ids: [...ALL],
    saved: {},
    store: 'ready',
    durable: true,
    over: {},
    marks: { inventory: [{ id: FAILED, at: at(0, 11, 30), status: 'failed' }] },
    runs: { inventory: INVENTORY_RUNS },
    broken: {},
    lost: new Set(),
    clashes: () => [],
    made: {},
    agents: AGENTS,
    ...more,
  }
}

/** A run happens: the worker knows all of it, and its event says only ids, times and states. */
export async function runs(host: TestHost, world: Cron, id: string, run: Json): Promise<void> {
  const before = (world.runs[id]?.runs ?? []) as Json[]
  world.runs[id] = { ...world.runs[id], runs: [run, ...before.filter((r) => r.id !== run.id)] }
  // As the worker: the last run is one that started; a fire that started nothing leaves it.
  if (run.status !== 'running' && run.started_at != null) world.over[id] = { ...world.over[id], last: run }
  if (['failed', 'blocked', 'interrupted'].includes(String(run.status))) world.over[id].last_failed = run
  const { error: _, session_id: __, check: _check, ...news } = run
  await host.emitObserved('cron::on-run', { schedule_id: id, run: news } as never)
}

const notFound = (id: unknown) => new HostError('SCHEDULE_NOT_FOUND', `there is no saved schedule '${id}'`)

/** The app over `world`, at 14:26:48 on Friday 18 December 2026, in São Paulo. */
export async function app(
  world: Cron,
  { hold, ...options }: Partial<TestHostOptions> & { hold?: Held } = {},
): Promise<TestHost> {
  let revision = 3
  const jobOf = (id: string): Job => world.saved[id] ?? JOBS[id]
  const jobs = () => ({ ...JOBS, ...world.saved })
  const row = (id: string, now: number): Json => {
    const [found] = world.ids.includes(id) ? rows([id], now, jobs()) : []
    if (!found) throw notFound(id)
    return { ...found, ...world.over[id] }
  }
  const change = (id: string, more: Json, host: TestHost): Json => {
    if (row(id, host.clock).origin !== 'saved') throw notFound(id)
    world.over[id] = { ...world.over[id], ...more, revision: ++revision }
    return { schedule: row(id, host.clock), durable: world.durable }
  }
  const answers: Record<string, (payload: Json, host: TestHost) => unknown> = {
    'cron::schedules::list': (_, host) => ({
      store: world.store,
      durable: world.durable,
      clock: { ...clockOf(), now: host.clock },
      schedules: world.ids
        .map((id) => row(id, host.clock))
        .sort((a, b) => Number(a.next_at ?? Infinity) - Number(b.next_at ?? Infinity)),
    }),
    'cron::schedules::get': ({ id }, host) => {
      const found = row(String(id), host.clock)
      const target = found.target as Json | undefined
      const full = target?.agent
        ? { agent: { chat: 'cron-digest', prompt: 'Summarise open PRs', ...(target.agent as Json) } }
        : { ...target, input: { full: true } }
      return { schedule: { ...found, target: full }, durable: world.durable }
    },
    'cron::schedules::fires': ({ from, to, max_per_schedule }) => {
      const answer = firesAnswer(Number(from), Number(to), Number(max_per_schedule), world.ids, world.marks, jobs())
      for (const s of answer.schedules as { id: string; fires?: number[] }[]) {
        s.fires = s.fires?.filter((t) => t !== world.over[s.id]?.skipped_at)
      }
      return answer
    },
    'cron::schedules::preview': ({ expression, count, except }, host) => {
      const job = world.ids.map(jobOf).find((j) => j.row.expression === expression)
      const from = host.clock + 1
      const fires = job
        ? firesOf(job, from, from + 40 * 86_400_000).slice(0, Number(count))
        : [0, 1, 2, 3, 4].slice(0, Number(count)).map((i) => at(i < 1 ? 3 : 3 + i, 9))
      return {
        clock: clockOf(),
        fires,
        description: { kind: 'custom' },
        per_day: job?.row.per_day ?? 1,
        clashes: world.clashes(String(expression)).filter((c) => c.id !== except),
      }
    },
    'cron::runs::list': ({ id }) => ({ id, origin: 'saved', runs: [], ...world.runs[String(id)] }),
    'cron::schedules::pause': ({ id }, host) => change(String(id), { enabled: false, next_at: undefined }, host),
    'cron::schedules::resume': ({ id }, host) => {
      const [next] = firesOf(jobOf(String(id)), host.clock + 1, host.clock + 40 * 86_400_000)
      return change(String(id), { enabled: true, next_at: next }, host)
    },
    'cron::schedules::skip': ({ id, scheduled_at, undo }, host) => {
      const of = String(id)
      const at = Number(scheduled_at)
      const { next_at, skipped_at } = row(of, host.clock)
      if (at <= host.clock) throw new HostError('TOO_LATE', 'the time has come already')
      if (at !== (undo ? skipped_at : next_at)) throw new HostError('INVALID_SKIP', 'only the next time can be skipped')
      const [after] = firesOf(jobOf(of), at + 1, at + 40 * 86_400_000)
      const now = undo
        ? { next_at: at, skipped_at: undefined, skipped_by: undefined }
        : { next_at: after, skipped_at: at, skipped_by: { name: 'iii app' } }
      world.over[of] = { ...world.over[of], ...now }
      return { schedule: row(of, host.clock), durable: world.durable }
    },
    'cron::schedules::update': ({ id, revision: read, ...fields }, host) => {
      check(fields, false)
      if (read !== undefined && read !== row(String(id), host.clock).revision) {
        throw new HostError('REVISION_CONFLICT', 'the schedule changed meanwhile')
      }
      return change(String(id), fields, host)
    },
    'cron::schedules::agents': () => world.agents,
    'cron::schedules::create': ({ id, ...fields }, host) => {
      check(fields, true)
      // As the worker: asked again under the same id, the same answer, or ALREADY_EXISTS when it asks for another.
      const of = typeof id === 'string' ? id : 'made-here'.padEnd(32, '0')
      const before = world.made[of]
      if (before !== undefined && before !== JSON.stringify(fields))
        throw new HostError('ALREADY_EXISTS', `there is a schedule '${of}'`)
      if (before === undefined) {
        world.made[of] = JSON.stringify(fields)
        world.saved[of] = { ...JOBS.digest, row: { ...JOBS.digest.row, id: of } }
        world.ids.push(of)
        world.over[of] = { ...(fields as Json), revision: 1 }
      }
      return { schedule: row(of, host.clock), durable: world.durable }
    },
    'cron::schedules::delete': ({ id }, host) => {
      row(String(id), host.clock)
      world.ids = world.ids.filter((x) => x !== id)
      return { deleted: true, id }
    },
    'cron::schedules::run': ({ id }, host) => {
      if (row(String(id), host.clock).origin !== 'saved') throw notFound(id)
      return { run: { id: 'new'.padEnd(32, '0'), status: 'running', started_at: host.clock } }
    },
  }
  const calls = Object.fromEntries(
    Object.entries(answers).map(([fn, answer]) => [
      fn,
      (payload: unknown, host: TestHost) => {
        if (world.broken[fn]) throw world.broken[fn]
        const said = JSON.parse(JSON.stringify(answer(payload as Json, host)))
        if (world.lost.delete(fn)) throw new HostError('timeout', 'no answer')
        return hold ? hold.pass(fn, said) : said
      },
    ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'cron',
    now: NOW,
    ...options,
    env: { timeZone: SAO_PAULO, ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** Answers of `fn` that are slow on their way: each says what the worker knew when it was asked. */
export class Held {
  private waiting: (() => void)[] | null = null
  constructor(readonly fn: string) {}

  hold(): void {
    this.waiting = []
  }

  async letGo(host: TestHost): Promise<void> {
    const waiting = this.waiting ?? []
    this.waiting = null
    for (const go of waiting) go()
    await host.tick(1)
  }

  pass(fn: string, answer: unknown): unknown {
    const { waiting } = this
    return waiting && fn === this.fn ? new Promise((done) => waiting.push(() => done(answer))) : answer
  }
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'label', 'badge']) {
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
