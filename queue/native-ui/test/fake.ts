/** The queue worker as the app sees it: its answers over Acme's queues, which change as the app asks. */
import {
  createTestHost,
  HostError,
  type NodeView,
  type TestHost,
  type TestHostOptions,
} from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { CLOCK, INSIDE, LETTERS, LETTERS_OF, NOW, type QueueRow, queues, STOCK, TOTALS_THEN, VISIT } from './data'

type Json = Record<string, unknown>

export interface World {
  adapter: string
  can: { dead: boolean; totals: boolean; waiting: boolean; replace: boolean }
  queues: QueueRow[]
  dead: Record<string, Json[]>
  /** What waits or runs of what went back, by queue. */
  line: Record<
    string,
    { id: string; sent_at: number; tries: number; next_at: number; payload: unknown; running?: boolean }[]
  >
  /** What becomes of one that goes back: handled when it is next looked at, by default. */
  fate: 'done' | 'line' | 'running' | 'again' | 'dead'
  /** A function that fails, and how; for one message with its id after a space. */
  broken: Record<string, HostError>
  /** While it is set, what the queues are now is only told once it resolves. */
  slow: Promise<void> | null
  /** How many dead letters a search by id looks at in the ten seconds it has; null: all of them. */
  reach: number | null
  /** RabbitMQ's quorum queues up to 4.2: of more than 10,000, what was looked at goes behind the others. */
  quorum: boolean
  /** So long after it was asked, in the test's time, the app gets what gave up then. */
  late: number
  coming: { at: number; come: () => void }[]
  /** How far the worker's clock is ahead of the device's, ms. */
  ahead: number
  /** What the app sent and defined. */
  published: Json[]
  defined: Json[]
}

export function world(more: Partial<World> = {}): World {
  return {
    adapter: 'builtin',
    can: { dead: true, totals: true, waiting: true, replace: true },
    queues: queues(),
    dead: Object.fromEntries(Object.entries(LETTERS_OF).map(([k, v]) => [k, [...v]])),
    line: {},
    fate: 'done',
    broken: {},
    slow: null,
    reach: null,
    quorum: false,
    late: 0,
    coming: [],
    ahead: 0,
    published: [],
    defined: [],
    ...more,
  }
}

/** The value with `next` where `path` says, as the worker puts it. */
function putAt(value: unknown, [step, ...rest]: (string | number)[], next: unknown): unknown {
  if (step === undefined) return next
  const inside = value as Record<string | number, unknown> | null
  if (!inside || typeof inside !== 'object' || (rest.length && !(step in inside))) {
    throw new HostError('queue_error', `there is no '${step}' in this message`)
  }
  const changed = putAt(inside[step], rest, next)
  return Array.isArray(inside) ? inside.map((v, i) => (i === step ? changed : v)) : { ...inside, [step]: changed }
}

/** A dead letter without what it holds, as the worker tells it then. */
const bare = ({ payload, ...letter }: Json): Json => {
  const envelope = payload as Json | null
  const calls = envelope && 'backoff_ms' in envelope && 'data' in envelope ? { function_id: envelope.function_id } : {}
  return { ...letter, ...calls }
}

/** A dead letter as its start, as `src/cut.rs` cuts it: the first 200 of a long list, the start of a long text. */
const short = (letter: Json): Json => {
  if (JSON.stringify(letter.payload).length <= 65_536) return letter
  const cut: Json[] = []
  const walk = (value: unknown, path: (string | number)[]): unknown => {
    if (typeof value === 'string' && value.length > 60_000) {
      cut.push({ path, kept: 60_000, of: value.length })
      return value.slice(0, 60_000)
    }
    if (Array.isArray(value) && value.length > 200) {
      cut.push({ path, kept: 200, of: value.length })
      return value.slice(0, 200)
    }
    if (!value || typeof value !== 'object' || Array.isArray(value)) return value
    return Object.fromEntries(Object.entries(value).map(([name, v]) => [name, walk(v, [...path, name])]))
  }
  const payload = walk(letter.payload, [])
  return cut.length ? { ...letter, payload, cut } : letter
}

/** RabbitMQ lets nobody look at what gave up in `queue` for half an hour: `TookNoneBack` in its adapter. */
export function letAlone(w: World, queue: string): World {
  const error = new HostError(
    'queue_error',
    `RabbitMQ takes no messages back into 'iii.__fn_queue::${queue}::dlq.queue': it is full (\`max-length\` with \`reject-publish\`), or its binding is gone. A look would count as a failed delivery of what it reads, and RabbitMQ deletes a message with too many of them, so nobody looks for 30 min. To put all of them back in line still works`,
  )
  w.adapter = 'rabbitmq'
  for (const fn of ['dead', 'find', 'redrive-messages', 'discard-messages']) w.broken[`queue::${fn} ${queue}`] = error
  return w
}

/** Only these queues, and what gave up in them. */
export const only = (names: string[], more: Partial<World> = {}): World => {
  const w = world(more)
  w.queues = w.queues.filter((q) => names.includes(q.name))
  return w
}

/** With how many were there before the last minutes, as the worker counts it from what is there now. */
export function counted(q: QueueRow): QueueRow {
  const recent = q.recent as Record<'arrived' | 'done' | 'gave_up', number[]> | null | undefined
  if (!recent) return q
  const of = (counts: number[]) => counts.reduce((a, b) => a + b, 0)
  const here = Number(q.depth ?? 0) + Number(q.running ?? 0)
  const before = Math.max(0, here + of(recent.done) + of(recent.gave_up) - of(recent.arrived))
  return { ...q, recent: { there_before: before, ...recent } }
}

/** The worker's word on them, by its own rule: `is_apart` and `moves` in `src/overview.rs`. */
function apart(q: QueueRow, now: number): boolean {
  const left = q.left_behind as { depth: number } | undefined
  if (!(q.internal || q.internal_to) || q.no_listener || left?.depth || q.dlq_depth !== 0) return false
  const recent = q.recent as { done: number[]; gave_up: number[]; there_before: number } | null | undefined
  const goesOn = !!recent && (!recent.there_before || [...recent.done, ...recent.gave_up].some((n) => n > 0))
  if (q.depth === 0 || goesOn) return true
  if (q.running) return !(q.running_since && now - Number(q.running_since) > 30 * 60_000)
  return !!q.nobody_runs_since && now - Number(q.nobody_runs_since) < 60_000
}

/** With the queues inside other workers among them, as the worker answers. */
export function inside(w = world()): World {
  w.queues = [...w.queues, ...INSIDE()].sort((a, b) => (a.name < b.name ? -1 : 1))
  return w
}

export async function app(
  w: World,
  { stay, ...options }: Partial<TestHostOptions> & { stay?: boolean } = {},
): Promise<TestHost> {
  const named = (p: Json) => String(p.queue ?? p.topic)
  const check = (fn: string, id?: unknown) => {
    const error = w.broken[`${fn} ${id}`] ?? w.broken[fn]
    if (error) throw error
  }
  const rowOf = (name: string) => w.queues.find((q) => q.name === name)
  const take = (name: string, id: unknown): Json | undefined => {
    const dead = w.dead[name] ?? []
    const letter = dead.find((l) => l.id === id)
    if (!letter) return undefined
    w.dead[name] = dead.filter((l) => l !== letter)
    const row = rowOf(name)
    if (row?.dlq_depth != null) row.dlq_depth -= 1
    return letter
  }
  /** Takes a dead letter out, and does with it what `fate` says. */
  const back = (name: string, id: unknown, host: TestHost, changes: Json[] = []): boolean => {
    const found = (w.dead[name] ?? []).find((l) => l.id === id)
    if (!found) return false
    const row = rowOf(name)
    const named = !!row?.config
    const inside = named ? (found.payload as Json).data : found.payload
    const data = changes.reduce<unknown>((d, c) => putAt(d, c.path as string[], c.value), inside)
    const payload = named ? { ...(found.payload as Json), data } : data
    take(name, id)
    if (w.fate === 'dead') {
      // It gives up again: at the end of the list, as a new one.
      w.dead[name].push({ ...found, payload })
      if (row?.dlq_depth != null) row.dlq_depth += 1
      if (row?.failed != null) row.failed += 1
      return true
    }
    if (w.fate === 'done' && !row?.no_listener) {
      if (row?.delivered != null) row.delivered += 1
      return true
    }
    if (row?.depth != null) row.depth += 1
    w.line[name] ??= []
    w.line[name].push({
      id: String(id),
      sent_at: Number(found.sent_at),
      tries: w.fate === 'again' ? 1 : 0,
      next_at: w.fate === 'again' ? host.clock + w.ahead + 10_000 : 0,
      payload,
      running: w.fate === 'running',
    })
    return true
  }
  const some = (p: Json): string[] => {
    const ids = p.message_ids as string[]
    if (!Array.isArray(ids) || !ids.length || ids.length > 300) {
      throw new HostError('queue_error', 'message_ids takes 1 to 300 ids')
    }
    return [...new Set(ids)]
  }
  /** The ones asked for that it comes to in time, and what it says of the others. */
  const search = (p: Json) => {
    const all = w.dead[named(p)] ?? []
    const n = Math.min(all.length, ((w.reach ?? Number.POSITIVE_INFINITY) * Number(p.max_ms ?? 10_000)) / 10_000)
    const near = new Set(all.slice(0, n).map((l) => String(l.id)))
    const left = some(p).filter((id) => !near.has(id))
    const said =
      left.length && n < all.length
        ? { gone: [], not_found_yet: { message_ids: left, looked_at: n, of: all.length } }
        : { gone: left }
    return { here: some(p).filter((id) => near.has(id)), said }
  }
  const shown = (p: Json, kept: Json[]) => {
    const page = p.payloads === false ? kept.map(bare) : p.shorten ? kept.map(short) : kept
    let left = Number(p.max_bytes ?? Number.POSITIVE_INFINITY)
    return page.filter((l, i) => {
      left -= l.cut ? JSON.stringify(l).length : Number(l.size_bytes ?? 0)
      return i === 0 || left >= 0
    })
  }
  const deadOf = (p: Json): Json[] => {
    const from = Number(p.offset ?? 0)
    return shown(p, (w.dead[named(p)] ?? []).slice(from, from + Number(p.limit ?? 50)))
  }
  /** Hands back the first `n`, once they were looked at. */
  const lookedAt = (name: string, n: number) => {
    const all = w.dead[name] ?? []
    if (w.quorum && all.length > 10_000) w.dead[name] = [...all.slice(n), ...all.slice(0, n)]
  }
  /** Tells what is so now, but only after `w.late`. */
  const late = (answer: unknown, h: TestHost) => {
    if (!w.late) return answer
    const told = structuredClone(answer)
    return new Promise((resolve) => w.coming.push({ at: h.clock + w.late, come: () => resolve(told) }))
  }
  const calls: Record<string, (payload: Json, host: TestHost) => unknown> = {
    'queue::overview': (_p: unknown, h: TestHost) => {
      check('queue::overview')
      const at = h.clock + w.ahead
      const rows = w.queues.map(counted).map((q) => (apart(q, at) ? { ...q, apart: true } : q))
      const now = { adapter: w.adapter, can: w.can, clock: { ...CLOCK, now: at }, queues: rows }
      if (!w.slow) return now
      const told = structuredClone(now)
      return w.slow.then(() => told)
    },
    'queue::dead': (p: Json, h: TestHost) => {
      check('queue::dead', p.topic)
      const page = deadOf(p)
      lookedAt(named(p), Number(p.offset ?? 0) + Number(p.limit ?? 50))
      return late(page, h)
    },
    'queue::find': (p: Json, h: TestHost) => {
      check('queue::find', p.topic)
      const { here, said } = search(p)
      const kept = (w.dead[named(p)] ?? []).filter((l) => here.includes(String(l.id)))
      return late({ messages: shown(p, kept), ...said }, h)
    },
    'queue::waiting': (p: Json) => {
      check('queue::waiting')
      if (!w.can.waiting) throw new HostError('queue_error', 'this adapter cannot list what waits')
      const line = w.line[named(p)] ?? []
      const waits = line.filter((m) => !m.running)
      const asked = p.message_ids ? some(p) : null
      const wanted = (m: { id: string }) => !asked || asked.includes(m.id)
      return {
        queue: named(p),
        running: line.filter((m) => m.running && wanted(m)).map((m) => m.id),
        waiting: Math.max(waits.length, (rowOf(named(p))?.depth ?? 0) - (line.length - waits.length)),
        retrying: waits.filter((m) => m.tries).length,
        messages: waits
          .filter(wanted)
          .slice(0, asked ? undefined : Number(p.limit ?? 50))
          .map(({ payload, running: _, ...m }) => (p.payloads ? { ...m, payload } : m)),
      }
    },
    'queue::redrive-messages': (p: Json, h: TestHost) => {
      check('queue::redrive-messages', named(p))
      const { here, said } = search(p)
      return { queue: named(p), redriven: here.filter((id) => back(named(p), id, h)), ...said }
    },
    'queue::redrive': (p: Json, h: TestHost) => {
      check('queue::redrive')
      const all = [...(w.dead[named(p)] ?? [])]
      const row = rowOf(named(p))
      const n = row?.dlq_depth ?? all.length
      for (const l of all) back(named(p), l.id, h)
      if (row) row.dlq_depth = 0
      return { queue: named(p), redriven: n }
    },
    'queue::replace': (p: Json, h: TestHost) => {
      check('queue::replace')
      if (!(p.changes as Json[] | undefined)?.length) throw new HostError('queue_error', 'changes is empty')
      const replaced = back(named(p), p.message_id, h, p.changes as Json[])
      return { queue: named(p), message_id: p.message_id, replaced }
    },
    'queue::discard-messages': (p: Json) => {
      check('queue::discard-messages', named(p))
      const { here, said } = search(p)
      return { queue: named(p), discarded: here.filter((id) => take(named(p), id)), ...said }
    },
    'queue::publish': (p: Json) => {
      check('queue::publish')
      w.published.push(p)
      const row = rowOf(named(p))
      if (row?.delivered != null && w.fate === 'done') row.delivered += 1
      return null
    },
    'queue::define': (p: Json) => {
      check('queue::define')
      w.defined.push(p)
      const row = rowOf(named(p))
      if (row) row.config = p.config
      return { queue: p.queue }
    },
  }
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'queue',
    now: NOW,
    env: { timeZone: 'America/Sao_Paulo', width: 390, height: 780, ...options.env },
    storage: {
      visits: { base: null, last: { at: VISIT, queues: TOTALS_THEN } } as never,
      ...options.storage,
    },
    ui: options.ui,
    memoryLimit: options.memoryLimit,
    calls: calls as TestHostOptions['calls'],
    log: () => undefined,
  })
  if (!stay) {
    await host.mount(host.ready.pages[0].name)
    await host.settle()
  }
  return host
}

/** Time goes by, with the late answers in it. */
export async function pass(host: TestHost, w: World, ms: number): Promise<void> {
  for (const end = host.clock + ms; host.clock < end; ) {
    await host.tick(50)
    for (const one of w.coming.filter((c) => c.at <= host.clock)) {
      w.coming.splice(w.coming.indexOf(one), 1)
      one.come()
      await host.settle()
    }
  }
}

/** Someone else took these: put back, or thrown away. */
export function takeAway(w: World, name: string, ids: readonly unknown[]): void {
  const row = w.queues.find((q) => q.name === name)
  const left = (w.dead[name] ?? []).filter((l) => !ids.includes(l.id))
  if (row?.dlq_depth != null) row.dlq_depth -= (w.dead[name] ?? []).length - left.length
  w.dead[name] = left
}

/** One that was put back is done, or gives up again, as the worker counts it. */
export function settle(w: World, name: string, id: unknown, how: 'done' | 'dead'): void {
  const [row, line] = [w.queues.find((q) => q.name === name), w.line[name] ?? []]
  const one = line.find((m) => m.id === id)
  w.line[name] = line.filter((m) => m !== one)
  if (row?.depth) row.depth -= 1
  if (how === 'done') {
    if (row?.delivered != null) row.delivered += 1
    return
  }
  const letter = [...LETTERS, ...STOCK].find((l) => l.id === id) as Json
  w.dead[name] = [...(w.dead[name] ?? []), { ...letter, payload: one?.payload ?? letter.payload }]
  if (row?.dlq_depth != null) row.dlq_depth += 1
  if (row?.failed != null) row.failed += 1
}

/** Every text on the screen under a node, in order. */
export function read(host: TestHost, target?: string): string {
  const out: string[] = []
  const walk = (node: NodeView | null) => {
    const props = node?.props ?? {}
    if (!node || props.visible === false) return
    for (const key of ['title', 'headline', 'text', 'subtitle', 'label', 'detail', 'description', 'badge']) {
      const v = props[key]
      if (typeof v === 'string' && v) out.push(v)
    }
    if (Array.isArray(props.parts)) {
      out.push(
        (props.parts as (string | { text: string })[])
          .map((p) => (typeof p === 'string' ? p : p.text))
          .join(' ')
          .replace(/ ([.,;:!?)])/g, '$1'),
      )
    }
    for (const item of (props.items as Json[] | undefined) ?? []) {
      if (item && typeof item === 'object') {
        out.push([[item.title, item.detail].filter(Boolean).join(': '), item.end].filter(Boolean).join(' | '))
      }
    }
    if (Array.isArray(props.legend)) out.push(...(props.legend as string[]))
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out.join('\n').replaceAll('\u00a0', ' ')
}

/** The calls of a function, newest last. */
export const called = (host: TestHost, fn: string): Json[] =>
  host.requests
    .filter((r) => r.method === 'call' && (r.args.fn ?? r.args.functionId) === fn)
    .map((r) => r.args.payload as unknown as Json)
/** The ids the app asked `fn` about, in order. */
export const idsOf = (host: TestHost, fn: string): unknown[] =>
  called(host, fn).flatMap((p) => (p.message_ids as unknown[] | undefined) ?? [p.message_id])
/** Whether a node is there and nothing around it is hidden. */
export const has = (host: TestHost, tag: string): boolean => {
  const walk = (node: NodeView | null): boolean =>
    !!node &&
    node.props?.visible !== false &&
    (node.props?.testTag === tag || Object.values(node.slots ?? {}).some((children) => children.some(walk)))
  return walk(host.tree())
}
