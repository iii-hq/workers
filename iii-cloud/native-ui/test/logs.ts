/**
 * What courier and shop wrote, line by line, and what iii cloud and the
 * worker answer about it: `/logs`, its histogram and its facets, and
 * `iii-cloud::logs::said`, counted from the same lines. courier's tracker
 * keeps every route in memory since #57 and falls six times; one order of
 * shop waits for its carrier. Everything here is made up.
 */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { at, DEATHS, HOUR, iso, type Json, MINUTE, NOW } from './world'

const SECOND = 1000
/** When #57 went live. */
export const LIVE = at(0, 13, 53, 56)
/** The first line there is: a day and a bit. */
const BEGAN = NOW - 25 * HOUR

export interface Written {
  t: number
  worker: string | null
  source: string
  level: 'debug' | 'info' | 'warn' | 'error'
  text: string
  body?: string
  trace?: string
  deployment?: string
  /** Which sentence it says, and with which values. */
  spec: number
  values: string[]
}
type Kind = 'number' | 'duration' | 'size' | 'time' | 'id' | 'address' | 'email' | 'text'
interface Spec {
  id: string
  worker: string | null
  source?: string
  level: Written['level']
  say: string
  kinds: Kind[]
}
const SPECS: Spec[] = [
  {
    id: 'oom',
    worker: 'tracker',
    level: 'error',
    say: 'FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory',
    kinds: [],
  },
  {
    id: 'route503',
    worker: 'api',
    level: 'error',
    say: 'GET /parcels/{0}/route 503, tracker sent no reply',
    kinds: ['id'],
  },
  { id: 'pos503', worker: 'api', level: 'error', say: 'POST /positions 503, tracker sent no reply', kinds: [] },
  { id: 'slow', worker: 'api', level: 'warn', say: 'GET /parcels/{0}/route took {1} s', kinds: ['id', 'number'] },
  {
    id: 'grew',
    worker: 'tracker',
    level: 'warn',
    say: 'history grew {0} MiB in a minute, nothing dropped',
    kinds: ['number'],
  },
  {
    id: 'left',
    worker: null,
    source: 'engine',
    level: 'warn',
    say: 'tracker left, exit code {0}, out of memory. Starting it again',
    kinds: ['number'],
  },
  { id: 'kept', worker: 'tracker', level: 'info', say: 'kept {0} routes, {1} MiB', kinds: ['number', 'number'] },
  { id: 'started', worker: 'tracker', level: 'info', say: 'started, {0} routes', kinds: ['number'] },
  {
    id: 'last20',
    worker: 'tracker',
    level: 'info',
    say: 'kept the last 20 positions of {0} couriers',
    kinds: ['number'],
  },
  { id: 'parcel', worker: 'api', level: 'info', say: 'GET /parcels/{0} 200 in {1}', kinds: ['id', 'duration'] },
  { id: 'position', worker: 'api', level: 'info', say: 'POST /positions 202 in {0}', kinds: ['duration'] },
  { id: 'health', worker: 'api', level: 'debug', say: 'GET /health 200', kinds: [] },
  { id: 'route', worker: 'api', level: 'info', say: 'GET /parcels/{0}/route 200 in {1}', kinds: ['id', 'duration'] },
  { id: 'told', worker: 'notify', level: 'info', say: 'told {0} that parcel {1} is near', kinds: ['email', 'id'] },
  {
    id: 'token',
    worker: 'notify',
    level: 'warn',
    say: 'the token of courier {0} is old, asked for another',
    kinds: ['id'],
  },
  {
    id: 'often',
    worker: 'api',
    level: 'warn',
    say: '{0} asks too often, it waits {1} s',
    kinds: ['address', 'number'],
  },
  { id: 'queue', worker: null, source: 'engine', level: 'info', say: 'queue near: {0} waiting', kinds: ['number'] },
  {
    id: 'retry',
    worker: 'notify',
    level: 'warn',
    say: 'the push service said busy, attempt {0} of 5',
    kinds: ['number'],
  },
  // shop, one order from start to end.
  { id: 'o-in', worker: 'site', level: 'info', say: 'POST /orders, {0} things in it', kinds: ['number'] },
  { id: 'o-stock', worker: 'orders', level: 'info', say: 'order {0} is in stock', kinds: ['id'] },
  { id: 'o-ask', worker: 'shipping', level: 'info', say: 'asked the carrier for a label of order {0}', kinds: ['id'] },
  { id: 'o-label', worker: 'shipping', level: 'info', say: 'the carrier answered in {0}', kinds: ['duration'] },
  { id: 'o-done', worker: 'orders', level: 'info', say: 'order {0} goes out tomorrow', kinds: ['id'] },
  { id: 'o-200', worker: 'site', level: 'info', say: 'POST /orders 201 in {0}', kinds: ['duration'] },
]
const AT = new Map(SPECS.map((s, i) => [s.id, i]))

const rand = (seed: number) => {
  let x = seed
  return () => {
    x = (x * 1103515245 + 12345) % 2147483648
    return x / 2147483648
  }
}
const hex = (n: number): string => (((n * 2654435761) % 4294967296) >>> 0).toString(16).padStart(8, '0').repeat(4)

const STACK = [
  '    at History.keep (/app/tracker/history.ts:41:19)',
  '    at onPosition (/app/tracker/index.ts:88:11)',
  '    at process.processTicksAndRejections (node:internal/process/task_queues:105:5)',
].join('\n')

let made: Record<string, Written[]> | null = null
/** Every line of an environment, oldest first. */
export function written(env: string): Written[] {
  made ??= { 'cour-prod': courier(), 'shop-prod': shop() }
  return made[env] ?? []
}

function line(t: number, id: string, values: (string | number)[] = [], more: Partial<Written> = {}): Written {
  const spec = SPECS[AT.get(id) as number]
  const said = values.map(String)
  return {
    t,
    worker: spec.worker,
    source: spec.source ?? 'worker',
    level: spec.level,
    text: spec.say.replace(/\{(\d)\}/g, (_, i) => said[i]),
    spec: AT.get(id) as number,
    values: said,
    ...more,
  }
}

function courier(): Written[] {
  const out: Written[] = []
  const r = rand(57)
  const some = (every: number, make: (t: number) => Written | null, from = BEGAN, to = NOW) => {
    for (let t = from + r() * every; t < to; t += every * (0.4 + 1.2 * r())) {
      const l = make(Math.floor(t))
      if (l) out.push(l)
    }
  }
  const parcel = () => 7600 + Math.floor(r() * 180)
  /** tracker is gone for half a minute after each fall. */
  const down = (t: number) => DEATHS.some((d) => t >= d && t < d + 30 * SECOND)
  let n = 0
  const trace = () => ({ trace: hex(++n) })
  some(1700, (t) => line(t, 'parcel', [parcel(), `${40 + Math.floor(r() * 90)} ms`], trace()))
  some(2900, (t) => (down(t) ? null : line(t, 'position', [`${6 + Math.floor(r() * 20)} ms`], trace())))
  some(10_000, (t) => line(t, 'health'))
  some(9_000, (t) => (down(t) ? null : line(t, 'route', [parcel(), `${90 + Math.floor(r() * 200)} ms`], trace())))
  some(21_000, (t) => line(t, 'told', [`customer${Math.floor(r() * 400)}@example.com`, parcel()]))
  some(20 * MINUTE, (t) => line(t, 'token', [`c-${100 + Math.floor(r() * 80)}`]))
  some(15 * MINUTE, (t) => line(t, 'often', [`203.0.113.${Math.floor(r() * 200)}`, 5 + Math.floor(r() * 25)]))
  some(MINUTE, (t) => line(t, 'queue', [Math.floor(r() * 14)]))
  some(25 * MINUTE, (t) => line(t, 'retry', [1 + Math.floor(r() * 3)]))
  some(30_000, (t) => line(t, 'last20', [183 + Math.floor(r() * 47)]), BEGAN, LIVE)
  some(
    30_000,
    (t) => {
      if (down(t)) return null
      const born = [LIVE, ...DEATHS].filter((d) => d <= t).pop() as number
      const full = Math.min(1, (t - born) / (11 * MINUTE))
      return line(t, 'kept', [Math.floor(925 + full * 2430), Math.floor(276 + full * 732)])
    },
    LIVE + 5_000,
  )
  some(76_000, (t) => (down(t) ? null : line(t, 'grew', [41 + Math.floor(r() * 36)])), LIVE + 3 * MINUTE)
  // Since 14:01 the routes are slow, and worse the fuller tracker is.
  some(38_000, (t) => (down(t) ? null : line(t, 'slow', [parcel(), (1.3 + r() * 6).toFixed(1)], trace())), at(0, 14, 1))
  out.push(line(LIVE + 1200, 'started', [0]))
  DEATHS.forEach((d, i) => {
    const t = d + 11_400 + i * 110
    out.push(line(t, 'oom', [], { body: STACK }))
    out.push(line(t + 38, 'left', [134]))
    for (let k = 0; k < 35; k++) out.push(line(Math.floor(t + 57 + r() * 28_000), 'route503', [parcel()], trace()))
    for (let k = 0; k < 22; k++) out.push(line(Math.floor(t + 80 + r() * 28_000), 'pos503', [], trace()))
    out.push(line(t + 29_600, 'started', [0]))
  })
  const all = out.filter((l) => l.t < NOW - 2000)
  for (const l of all)
    l.deployment =
      l.t >= LIVE - 20_000 && l.worker === 'tracker' && l.spec !== AT.get('last20')
        ? 'dep-cour-prod-57'
        : l.t >= LIVE
          ? 'dep-cour-prod-57'
          : 'dep-cour-prod-56'
  return all.sort((a, b) => a.t - b.t)
}

/** The order everybody asks about: 742 ms, 634 of them at the carrier. */
export const ORDER = 'a1f09c44a1f09c44a1f09c44a1f09c44'
function shop(): Written[] {
  const out: Written[] = []
  const one = (t: number, id: number, wait: number, trace: string) => {
    const w = { trace, deployment: 'dep-shop-prod-212' }
    out.push(
      line(t, 'o-in', [3], w),
      line(t + 24, 'o-stock', [id], w),
      line(t + 61, 'o-ask', [id], w),
      line(t + 61 + wait, 'o-label', [`${wait} ms`], w),
      line(t + 84 + wait, 'o-done', [id], w),
      line(t + 108 + wait, 'o-200', [`${108 + wait} ms`], w),
    )
  }
  const r = rand(214)
  for (let i = 0; i < 160; i++)
    one(NOW - 3 * HOUR + i * 66_000 + Math.floor(r() * 30_000), 5000 + i, 60 + Math.floor(r() * 90), hex(9000 + i))
  const t = at(0, 15, 8, 11) + 412
  // Two others at the same time: the carrier was slow for one of the three.
  one(t - 900, 5118, 88, hex(9998))
  one(t, 5120, 634, ORDER)
  one(t + 340, 5121, 71, hex(9999))
  return out.sort((a, b) => a.t - b.t)
}

// ── What iii cloud answers ──────────────────────────────────────────────────

const LEVELS = ['debug', 'info', 'warn', 'error']
const nano = (l: Written): string => iso(l.t).replace('Z', '123456Z')

function asked(env: string, q: Json, but?: string): Written[] {
  const since = q.since ? Date.parse(String(q.since)) : 0
  const until = q.until ? Date.parse(String(q.until)) : NOW
  const text = q.q ? String(q.q).toLowerCase() : null
  return written(env).filter(
    (l) =>
      l.t >= since &&
      l.t < until &&
      (but === 'level' || !q.level || LEVELS.indexOf(l.level) >= LEVELS.indexOf(String(q.level))) &&
      (but === 'worker' || !q.worker || l.worker === q.worker) &&
      (!q.source || l.source === q.source) &&
      (!q.deployment_id || l.deployment === q.deployment_id) &&
      (!q.trace_id || l.trace === q.trace_id) &&
      (!text || l.text.toLowerCase().includes(text)),
  )
}
const shown = (l: Written): Json => ({
  time: nano(l),
  source: l.source,
  deployment_id: l.deployment ?? null,
  group: null,
  worker: l.worker,
  level: l.level,
  message: l.body ? `${l.text}\n${l.body}` : l.text,
  trace_id: l.trace ?? null,
  span_id: null,
})
export const PAGE = 100

/** The log's routes of an environment; undefined: another route. */
export function answerLog(path: string, q: Json = {}): Json | undefined {
  const [, env, rest] = /\/environments\/([^/]+)\/logs(\/\w+)?$/.exec(path) ?? []
  if (!env) return undefined
  if (!rest) {
    const all = asked(env, q).reverse()
    const from = q.cursor ? Number(String(q.cursor).slice(1)) : 0
    const page = all.slice(from, from + PAGE)
    return {
      status: 200,
      body: { lines: page.map(shown), next_cursor: from + PAGE < all.length ? `c${from + PAGE}` : null },
    }
  }
  if (rest === '/histogram') {
    const [since, until] = [Date.parse(String(q.since)), Date.parse(String(q.until))]
    const step =
      [1, 5, 10, 15, 30, 60, 150, 300, 450, 600, 900, 3600].find((s) => s * 1000 * 24 >= until - since) ?? 3600
    const first = Math.ceil(since / (step * 1000)) * step * 1000
    const rows = Array.from({ length: Math.max(0, Math.ceil((until - first) / (step * 1000))) }, (_, i) => ({
      start: iso(first + i * step * 1000),
      debug: 0,
      info: 0,
      warn: 0,
      error: 0,
    }))
    for (const l of asked(env, q)) {
      const row = rows[Math.floor((l.t - first) / (step * 1000))]
      if (row) row[l.level]++
    }
    return { status: 200, body: { step_seconds: step, buckets: rows } }
  }
  const count = (of: Written[], key: (l: Written) => string | null) => {
    const by = new Map<string, Written[]>()
    for (const l of of) {
      const k = key(l)
      if (!k) continue
      const had = by.get(k)
      if (had) had.push(l)
      else by.set(k, [l])
    }
    return [...by]
      .map(([value, ls]) => {
        const bad = ls.filter((l) => l.level === 'error')
        const last = bad[bad.length - 1]
        return {
          value,
          count: ls.length,
          errors: bad.length,
          last_error: last ? { time: nano(last), message: last.text } : null,
        }
      })
      .sort((a, b) => b.count - a.count)
  }
  const plain = (rows: { value: string; count: number }[]) => rows.map(({ value, count }) => ({ value, count }))
  return {
    status: 200,
    body: {
      total: asked(env, q).length,
      levels: plain(count(asked(env, q, 'level'), (l) => l.level)),
      sources: plain(count(asked(env, q), (l) => l.source)),
      workers: { values: count(asked(env, q, 'worker'), (l) => l.worker), other: { values: 0, count: 0 } },
      deployments: { values: count(asked(env, q), (l) => l.deployment ?? null), other: { values: 0, count: 0 } },
    },
  }
}

// ── What the worker answers ─────────────────────────────────────────────────

const range = (kind: Kind, values: string[]): Json => {
  if (kind !== 'number' && kind !== 'duration') return {}
  const of = values.map((v) => Number.parseFloat(v)).sort((a, b) => a - b)
  return { min: of[0], max: of[of.length - 1] }
}
const buckets = (lines: Written[], from: number, to: number): number[] => {
  const out = Array.from({ length: 24 }, () => 0)
  for (const l of lines) out[Math.min(23, Math.floor(((l.t - from) / (to - from)) * 24))]++
  return out
}
/** As many lines as one call reads. */
export const MOST = 20_000

/** `iii-cloud::logs::said`, counted from the lines. */
export function answerSaid(p: Json, live: number | null = LIVE): Json {
  const env = String(p.environment_id)
  const [from, to] = [Date.parse(String(p.from)), Date.parse(String(p.to))]
  const q = { worker: p.worker ?? null, level: p.level ?? null, q: p.search ?? null }
  const window = (a: number, b: number) => asked(env, { ...q, since: iso(a), until: iso(b) })
  let lines = window(from, to)
  const total = lines.length
  // What went wrong is read whole, and of the rest every third line, all over the window.
  const cut = lines.length > MOST
  if (cut) lines = lines.filter((l, i) => LEVELS.indexOf(l.level) > 1 || i % 3 === 0)
  const known = env === 'cour-prod' && live !== null && to > live
  const [a, b] = [(live ?? 0) - (to - from), live ?? 0]
  const earlier = known ? window(a, b).filter((l) => l.spec !== AT.get('started')) : []
  const thin = earlier.length > MOST
  const partly =
    cut || thin
      ? 'Every line from before this version marked as a warning or an error was read, and a part of the others: what is unknown may have been said before.'
      : null
  const of = (all: Written[], spec: number) => all.filter((l) => l.spec === spec)
  const groups = SPECS.flatMap((s, i): Json[] => {
    const mine = of(lines, i)
    const old = of(earlier, i)
    const since = mine.filter((l) => l.t >= (live ?? 0) || l.deployment === 'dep-cour-prod-57')
    const ran = to - (live ?? 0)
    // What went wrong is always read to the last line.
    const unsure = LEVELS.indexOf(s.level) < 2 && (cut || thin)
    const gone = !unsure && known && !since.length && old.length * ran >= to - from
    if (!mine.length && !gone) return []
    const found = since.length > 0 && old.length > 0
    const state =
      !known || (unsure && !found) ? 'unknown' : gone ? 'gone' : since.length && !old.length ? 'new' : 'same'
    const told = gone ? old : mine
    const last = told[told.length - 1]
    return [
      {
        id: s.id,
        say: s.say,
        holes: s.kinds.map((kind, k) => {
          const by = new Map<string, number>()
          for (const l of told) by.set(l.values[k], (by.get(l.values[k]) ?? 0) + 1)
          const values = [...by].map(([value, count]) => ({ value, count })).sort((x, y) => y.count - x.count)
          return { kind, values: values.slice(0, 5), distinct: values.length, new: [], ...range(kind, [...by.keys()]) }
        }),
        worker: s.worker,
        source: s.source ?? 'worker',
        level: s.level,
        count: gone ? 0 : mine.length,
        first: iso(told[0].t),
        last: iso(last.t),
        buckets: (gone ? buckets([], from, to) : buckets(mine, from, to)).map((n) =>
          cut && !n && LEVELS.indexOf(s.level) < 2 ? null : n,
        ),
        state,
        sample: {
          at: iso(last.t),
          text: last.text,
          ...(last.body ? { body: last.body } : {}),
          ...(last.trace ? { trace_id: last.trace } : {}),
        },
        ...(known && !unsure ? { before: { count: old.length, buckets: buckets(old, a, b) } } : {}),
      },
    ]
  })
  const STATE: Record<string, number> = { new: 0, more: 1, same: 1, unknown: 1, gone: 2 }
  groups.sort(
    (x, y) =>
      STATE[String(x.state)] - STATE[String(y.state)] ||
      LEVELS.indexOf(String(y.level)) - LEVELS.indexOf(String(x.level)) ||
      Number(y.count) - Number(x.count),
  )
  return {
    total,
    read: lines.length,
    whole: { problems: true, others: !cut },
    capped: cut
      ? {
          at: null,
          reason: 'lines',
          message:
            'Every line marked as a warning or an error was read, and a part of the others: there are too many. Pick a shorter time to see them all.',
        }
      : null,
    compared:
      env === 'cour-prod'
        ? {
            deployment_id: 'dep-cour-prod-57',
            number: 57,
            live_at: live === null ? null : iso(live),
            from: known ? iso(a) : null,
            to: known ? iso(b) : null,
            read: earlier.length,
            whole: known ? { problems: true, others: !thin } : null,
            ...(known ? (partly ? { partly } : {}) : { unknown: 'This time ends before the version went live.' }),
          }
        : null,
    groups,
  }
}

/** `iii-cloud::logs::lines`: a hundred at a time, newest first. */
export function answerLines(p: Json): Json {
  const spec = AT.get(String(p.group)) ?? -1
  const all = asked(String(p.environment_id), { since: p.from, until: p.to, q: p.search ?? null })
    .filter((l) => l.spec === spec)
    .reverse()
  const from = p.cursor ? Number(p.cursor) : 0
  return {
    lines: all.slice(from, from + 100).map((l) => ({
      at: iso(l.t),
      text: l.text,
      ...(l.body ? { body: l.body } : {}),
      level: l.level,
      worker: l.worker,
      ...(l.deployment ? { deployment_id: l.deployment } : {}),
      ...(l.trace ? { trace_id: l.trace } : {}),
    })),
    cursor: from + 100 < all.length ? String(from + 100) : null,
    capped: null,
  }
}

/** The worker of the tests, with a log behind it. */
/** The places of a text's roles and tones in the catalogue: a row of a list has them as numbers. */
export const ROLE = { body: 0, strong: 1, small: 3, title: 7 } as const
export const TONES = { secondary: 1, muted: 2 } as const
/** To another view of a log: a choice where there is room for one, a button at the foot of a phone. */
export async function show(host: TestHost, view: 'In short' | 'Every line' | 'Side by side' | 'Two versions') {
  if (host.findAll('view').length) return host.select('view', (host.prop('view', 'options') as string[]).indexOf(view))
  return host.press(view === 'In short' ? 'in-short' : 'every-line')
}

/** The list was drawn, and came to its end: every host says so once for so many rows. */
export async function landed(host: TestHost) {
  const [list] = host.findAll('lines')
  if (list && host.prop('lines', 'anchor') === 'bottom' && host.items('lines').length)
    await host.emit('lines', 'endReached')
}

export const LOGS: Record<string, (payload: Json) => unknown> = {
  'iii-cloud::logs::said': (p) => answerSaid(p),
  'iii-cloud::logs::lines': answerLines,
}

/** What is said while somebody listens, a few lines at each beat. */
export function live(env: string, beat: number): Json[] {
  if (env !== 'cour-prod') return []
  const say = (id: string, values: (string | number)[], more: Partial<Written> = {}) =>
    shown(line(NOW, id, values, more))
  return [
    say('parcel', [7600 + (beat % 180), `${40 + ((beat * 37) % 90)} ms`], { trace: hex(70_000 + beat) }),
    ...(beat % 2 ? [say('position', [`${6 + (beat % 20)} ms`])] : []),
    ...(beat % 7 === 3 ? [say('slow', [7600 + (beat % 90), '4.2'])] : []),
  ]
}
