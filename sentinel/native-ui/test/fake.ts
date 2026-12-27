/** The sentinel worker as the iii app sees it: its answers over Acme's day, its rules, and its events. */

import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { DAY, HOUR } from '../src/model/time'
import { CAUSES, clockOf, GROUPS, type Group, type Json, look, NOW, SAO_PAULO, STATUS } from './data'

export interface World {
  groups: Record<string, Group>
  causes: Record<string, Json>
  /** Newest first. */
  looks: Json[]
  /** The history of a group, newest first. */
  moves: Record<string, Json[]>
  notes: Json[]
  status: Json
  /** What the last decision on a group replaced. */
  before: Record<string, Json>
  /** A function that fails, and how. */
  broken: Record<string, HostError>
  /** The group that counts the errors of this one: the two read the same now. */
  same?: Record<string, string>
  /** Functions whose answer is lost on the way: the worker does what it was asked. */
  lost?: string[]
  /** What an answer waits for, once the worker has it. */
  hold?: (fn: string) => Promise<void> | undefined
  /** How far the worker's clock is ahead of the phone's, ms. */
  ahead?: number
  /** What the router offers while the configuration names no model. */
  offers?: Json[]
}

export const world = (more: Partial<World> = {}): World => ({
  groups: structuredCloneable(GROUPS),
  causes: { wh: CAUSES.wh, reset: CAUSES.reset },
  looks: [look('wh'), look('reset', { created_ms: NOW - 5 * HOUR, finished_ms: NOW - 5 * HOUR + 240_000 })],
  moves: {
    wh: [
      {
        id: 'tr_4',
        from_status: 'investigating',
        to_status: 'diagnosed',
        reason: 'diagnosed',
        actor: 'agent',
        at_ms: NOW - 154 * 60_000,
      },
      {
        id: 'tr_3',
        from_status: 'regressed',
        to_status: 'investigating',
        reason: 'investigating',
        actor: 'investigation',
        at_ms: NOW - 158 * 60_000,
      },
      {
        id: 'tr_2',
        from_status: 'resolved',
        to_status: 'regressed',
        reason: 'regression',
        actor: 'ingest',
        at_ms: NOW - 221 * 60_000,
      },
      {
        id: 'tr_1',
        from_status: 'new',
        to_status: 'resolved',
        reason: 'resolved',
        actor: 'console',
        at_ms: NOW - 4 * DAY,
      },
    ],
  },
  notes: [],
  status: STATUS,
  before: {},
  broken: {},
  ...more,
})

/** A copy that a test may change: the messages are functions, so not `structuredClone`. */
const structuredCloneable = (groups: Record<string, Group>) =>
  Object.fromEntries(Object.entries(groups).map(([id, g]) => [id, { ...g, row: { ...g.row }, times: [...g.times] }]))

const keyOf = (id: unknown) => String(id).replace(/^grp_/, '')
const FIELDS = [
  'status',
  'ignore_rule',
  'ignore_baseline',
  'resolved_at_ms',
  'resolved_version',
  'resolve_until_version_change',
  'regressed_at_ms',
]

export function brief(w: World, id: string): Json | undefined {
  const cause = w.causes[id]
  const own = w.looks.find((l) => l.group_id === `grp_${id}`)
  return (
    cause && {
      id: `dgn_${id}`,
      investigation_id: own?.id ?? `inv_${id}`,
      created_ms: own?.finished_ms ?? NOW,
      summary: cause.summary,
      category: cause.category,
      confidence: cause.confidence,
      has_fix: !!cause.proposed_fix,
      related_groups: cause.related_groups,
    }
  )
}

const errors = (g: Group, id: string): Json[] =>
  g.times
    .map((t, i) => ({
      id: `occ_${id}_${g.times.length - 1 - i}`,
      at_ms: t,
      source: 'trace',
      trace_id: 'a'.repeat(32),
      span_id: 'b'.repeat(16),
      worker_version: i === 0 && id === 'wh' ? '2.1.0' : g.row.last_version,
      message: g.message(i),
      // The worker keeps all about the last five and the first one.
      has_evidence: i === 0 || i >= g.times.length - 5,
      settled: true,
      namespace_ambiguous: false,
    }))
    .reverse()

export type Options = Partial<TestHostOptions> & { zone?: string }

/** The only thing an answer needs of whoever serves it. */
export interface Wall {
  clock: number
}

const refused = (from: unknown, to: string) =>
  new HostError('invocation_failed', `handler error: sentinel/invalid_transition: cannot go from ${from} to ${to}`)

/** Without a version there is none to wait for, and the worker says so. */
const versioned = (g: Group) => {
  if (!g.row.last_version)
    throw new HostError('invocation_failed', `handler error: sentinel/invalid_request: it says no version of its own`)
}

/** What a person may decide on: an agent at work is stopped first. */
const DECIDABLE = ['new', 'diagnosed', 'regressed']
const MAX_LIMIT = 200

/** A message as a list carries it. */
const shorten = (o: Json, most: unknown): Json => {
  const said = String(o.message)
  return most && said.length > Number(most) ? { ...o, message: said.slice(0, Number(most)), message_cut: true } : o
}

/** The worker's functions over a world: as strict as it is, or a test proves nothing. */
export function answersOf(w: World): Record<string, (payload: Json, host: Wall) => unknown> {
  const find = (id: unknown): [string, Group] => {
    const key = keyOf(id)
    const g = w.groups[key]
    if (!g) throw new HostError('invocation_failed', `sentinel/not_found: group ${id}`)
    return [key, g]
  }
  const row = (id: string): Json => ({ ...w.groups[id].row })
  /** A decision, with what an undo puts back. */
  const decide = (id: unknown, host: Wall, fields: Json, reason: string, was = false): Json => {
    const [key, g] = find(id)
    // Nothing to do: the decision was already taken, by whoever it was.
    if (was) return { group_id: `grp_${key}`, status: g.row.status }
    w.before[key] = Object.fromEntries(FIELDS.map((f) => [f, g.row[f]]))
    const from = g.row.status
    g.row = { ...g.row, ...fields }
    w.moves[key] = [
      {
        id: `tr_${host.clock}`,
        from_status: from,
        to_status: g.row.status,
        reason,
        actor: 'console',
        at_ms: host.clock,
      },
      ...(w.moves[key] ?? []),
    ]
    return { group_id: `grp_${key}`, status: g.row.status, reason }
  }
  const open = {
    ignore_rule: undefined,
    ignore_baseline: undefined,
    resolved_at_ms: undefined,
    resolved_version: undefined,
    resolve_until_version_change: false,
    regressed_at_ms: undefined,
  }
  return {
    'sentinel::groups::list': ({ status, search, since_ms, limit = 50, with_diagnosis }) => {
      const wanted = (status ?? ['new', 'investigating', 'diagnosed', 'regressed']) as string[]
      const all = Object.entries(w.groups)
        .filter(([, g]) => wanted.includes(String(g.row.status)))
        .filter(([, g]) => !since_ms || Number(g.row.last_seen_ms) >= Number(since_ms))
        .filter(
          ([, g]) =>
            !search ||
            [g.row.title, g.row.function_id, g.row.service_name, g.message(0)]
              .join('\n')
              .toLowerCase()
              .includes(String(search)),
        )
        .sort(
          (a, b) =>
            Number(b[1].row.status === 'regressed') - Number(a[1].row.status === 'regressed') ||
            Number(b[1].row.last_seen_ms) - Number(a[1].row.last_seen_ms),
        )
      return {
        groups: all
          .slice(0, Math.min(MAX_LIMIT, Number(limit)))
          .map(([id]) => ({ ...row(id), ...(with_diagnosis ? { diagnosis: brief(w, id) } : {}) })),
        total: all.length,
        relevant_total: all.length,
        noise_total: 0,
      }
    },
    'sentinel::groups::get': ({ group_id }) => {
      const [key, g] = find(group_id)
      const mine = w.looks.filter((l) => l.group_id === group_id)
      return {
        group: row(key),
        same_as: w.same?.[key],
        message_sample: g.message(0),
        latest_occurrence: errors(g, key)[0],
        diagnosis: w.causes[key] && {
          id: `dgn_${key}`,
          investigation_id: mine[0]?.id ?? `inv_${key}`,
          group_id,
          session_id: mine[0]?.session_id ?? '',
          source: 'first_pass',
          model: 'm-1',
          created_ms: mine[0]?.finished_ms ?? NOW,
          valid: true,
          diagnosis: w.causes[key],
        },
        active_investigation: mine.find((l) => l.status === 'running'),
        latest_investigation: mine[0],
        trace_available: true,
      }
    },
    'sentinel::groups::activity': ({ group_ids, from_ms, times, viewer_timezone }, host) => {
      const from = Math.floor(Number(from_ms ?? host.clock - DAY) / HOUR) * HOUR
      const ids = (group_ids as string[] | undefined)?.map(keyOf) ?? Object.keys(w.groups)
      return {
        clock:
          viewer_timezone === SAO_PAULO
            ? clockOf(host.clock)
            : { timezone: 'UTC', now: host.clock, offsets: [{ from: 0, seconds: 0 }] },
        from_ms: from,
        to_ms: host.clock,
        cut: false,
        groups: ids.flatMap((id) => {
          const all = (w.groups[id]?.times ?? []).filter((t) => t >= from && t <= host.clock)
          if (!all.length) return []
          const hours = new Map<number, number>()
          for (const t of all) hours.set(Math.floor(t / HOUR) * HOUR, (hours.get(Math.floor(t / HOUR) * HOUR) ?? 0) + 1)
          return [
            {
              group_id: `grp_${id}`,
              hours: [...hours].map(([at_ms, count]) => ({ at_ms, count })),
              ...(times ? { times: all } : {}),
            },
          ]
        }),
      }
    },
    'sentinel::groups::history': ({ group_id }) => ({
      transitions: w.moves[keyOf(group_id)] ?? [],
      total: (w.moves[keyOf(group_id)] ?? []).length,
    }),
    'sentinel::occurrences::list': ({ group_id, offset = 0, limit = 50, message_max_chars }) => {
      const [key, g] = find(group_id)
      const all = errors(g, key)
      const until = Number(offset) + Math.min(MAX_LIMIT, Number(limit))
      return {
        occurrences: all.slice(Number(offset), until).map((o) => shorten(o, message_max_chars)),
        total: all.length,
      }
    },
    'sentinel::evidence::get': ({ occurrence_id, with_message }) => {
      const { said, ...kept } = evidence(w, String(occurrence_id))
      return with_message ? { ...kept, message: said } : kept
    },
    'sentinel::investigations::list': ({ limit = 50 }) => ({
      investigations: w.looks.slice(0, Math.min(MAX_LIMIT, Number(limit))),
      total: w.looks.length,
    }),
    'sentinel::investigations::get': ({ investigation_id }) => ({
      investigation: w.looks.find((l) => l.id === investigation_id),
      diagnoses: [],
      notes: w.notes,
    }),
    'sentinel::investigations::cancel': ({ investigation_id }, host) => {
      const it = w.looks.find((l) => l.id === investigation_id) as Json
      // One that ended is answered as it ended.
      if (it.status !== 'running') return it
      Object.assign(it, {
        status: 'cancelled',
        finished_ms: host.clock,
        duration_ms: host.clock - Number(it.created_ms),
      })
      w.groups[keyOf(it.group_id)].row.status = 'new'
      return it
    },
    'sentinel::investigate::models': () => ({ models: w.offers ?? [] }),
    'sentinel::investigate': ({ group_id, occurrence_id, model }, host) => {
      const running = w.looks.find((l) => l.group_id === group_id && l.status === 'running')
      if (running) return { investigation_id: running.id, session_id: running.session_id, existing: true }
      if (w.offers && !model) {
        throw new HostError('invocation_failed', 'handler error: sentinel/no_model: no model in the request')
      }
      const [key, g] = find(group_id)
      if (!DECIDABLE.includes(String(g.row.status))) throw refused(g.row.status, 'investigating')
      const it = look(key, {
        id: `inv_${key}_${w.looks.length}`,
        occurrence_id: occurrence_id ?? `occ_${key}_0`,
        status: 'running',
        created_ms: host.clock,
        finished_ms: undefined,
        duration_ms: undefined,
      })
      w.looks.unshift(it)
      g.row.status = 'investigating'
      return { investigation_id: it.id, session_id: it.session_id, existing: false }
    },
    'sentinel::groups::ignore': ({ group_id, rule }, host) => {
      const [, g] = find(group_id)
      const silent = g.row.status === 'ignored'
      if (!silent && !DECIDABLE.includes(String(g.row.status))) throw refused(g.row.status, 'ignored')
      if ((rule as Json).kind === 'version_change') versioned(g)
      const baseline = { occurrence_count: g.row.occurrence_count, worker_version: g.row.last_version }
      return decide(
        group_id,
        host,
        {
          ...open,
          regressed_at_ms: g.row.regressed_at_ms,
          status: 'ignored',
          ignore_rule: rule,
          ignore_baseline: baseline,
        },
        'ignored',
        silent && JSON.stringify(g.row.ignore_rule) === JSON.stringify(rule),
      )
    },
    'sentinel::groups::resolve': ({ group_id, until_version_change }, host) => {
      const [, g] = find(group_id)
      const shut = g.row.status === 'resolved'
      if (!shut && !DECIDABLE.includes(String(g.row.status))) throw refused(g.row.status, 'resolved')
      if (until_version_change === true) versioned(g)
      return decide(
        group_id,
        host,
        {
          ...open,
          status: 'resolved',
          resolved_at_ms: host.clock,
          resolved_version: g.row.last_version,
          resolve_until_version_change: until_version_change === true,
        },
        'resolved',
        shut && (g.row.resolve_until_version_change === true) === (until_version_change === true),
      )
    },
    'sentinel::groups::unignore': ({ group_id }, host) => {
      const { status } = find(group_id)[1].row
      if (status !== 'ignored') throw refused(status, 'new')
      return decide(group_id, host, { ...open, status: 'new' }, 'reopened')
    },
    'sentinel::groups::reopen': ({ group_id }, host) => {
      const { status } = find(group_id)[1].row
      if (status !== 'ignored' && status !== 'resolved') throw refused(status, 'new')
      return decide(group_id, host, { ...open, status: 'new' }, 'reopened')
    },
    'sentinel::groups::undo': ({ group_id }) => {
      const [key, g] = find(group_id)
      if (!w.before[key]) {
        throw new HostError(
          'invocation_failed',
          'sentinel/invalid_request: nothing to undo: something else happened to this group since',
        )
      }
      g.row = { ...g.row, ...w.before[key] }
      delete w.before[key]
      return { group_id, status: g.row.status, reason: 'undone' }
    },
    'sentinel::status': () => w.status,
  }
}

export async function app(w: World = world(), { zone = SAO_PAULO, ...options }: Options = {}): Promise<TestHost> {
  const calls = Object.fromEntries(
    Object.entries(answersOf(w)).map(([fn, answer]) => [
      fn,
      (payload: unknown, host: TestHost) => {
        if (w.broken[fn]) throw w.broken[fn]
        // What it says, a refusal too, is how things were when it was asked, however late it comes.
        const says = (): unknown => {
          const said = JSON.parse(JSON.stringify(answer(payload as Json, { clock: host.clock + (w.ahead ?? 0) })))
          if (w.lost?.includes(fn)) throw new HostError('timeout', `${fn} did not answer`)
          return said
        }
        const wait = w.hold?.(fn)
        if (!wait) return says()
        try {
          const said = says()
          return wait.then(() => said)
        } catch (e) {
          return wait.then(() => Promise.reject(e))
        }
      },
    ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'sentinel',
    now: NOW,
    ...options,
    env: { timeZone: zone, width: 390, height: 844, ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** What sentinel keeps of an error: its call, its log, its fields. */
function evidence(w: World, id: string): Json {
  const [, key, back] = /^occ_(\w+)_(\d+)$/.exec(id) ?? []
  const g = w.groups[key]
  const i = g ? g.times.length - 1 - Number(back) : -1
  if (!g || i < 0) throw new HostError('invocation_failed', `sentinel/not_found: occurrence ${id}`)
  if (i > 0 && i < g.times.length - 5) return { pruned: true, said: g.message(i) }
  const t = g.times[i] * 1_000_000
  const version = String(g.row.last_version ?? '')
  const said = g.message(i)
  const mail = g.row.service_name === 'mailer'
  // The last call takes as long as the error says; those around it began a little before.
  const seconds = Number(/in ([\d.]+) s/.exec(said)?.[1] ?? 1)
  const took = (n: number) => seconds + (2 - n) * 0.8
  const span = (n: number, name: string, more: Json = {}) => ({
    span_id: String(n).repeat(16),
    name,
    service_name: g.row.service_name,
    start_time_unix_nano: t - took(n) * 1e9,
    end_time_unix_nano: t,
    status: 'ok',
    attributes: {},
    events: [],
    depth: n,
    ...more,
  })
  return {
    said,
    pruned: false,
    evidence: {
      version: 1,
      captured_at_ms: g.times[i],
      settled: true,
      trace_id: 'a'.repeat(32),
      origin_span_id: '2'.repeat(16),
      propagated_through: [],
      trace_tags: {},
      spans: [
        span(0, 'execute cron::run'),
        span(1, `execute ${g.row.function_id}`, { function_id: g.row.function_id, status: 'error' }),
        span(2, mail ? 'SMTP mail.acme.example' : 'GET /stock', {
          status: 'error',
          status_description: said,
          attributes: mail
            ? { mailers: '3', open: /(\d+) open/.exec(said)?.[1] ?? '', limit: '10' }
            : {
                item: /KB-\d+/.exec(said)?.[0] ?? '',
                items: i === 0 ? '12' : '40',
                warehouse: 'main',
                'http.status': '504',
              },
        }),
      ],
      logs: [
        {
          timestamp_unix_nano: t - 1e9,
          severity_text: 'INFO',
          body: mail ? 'opening 4 connections' : 'asking for 40 items',
          attributes: {},
        },
        {
          timestamp_unix_nano: t,
          severity_text: 'ERROR',
          body: mail ? 'the mail server said 421' : 'upstream 504, warehouse-api',
          attributes: {},
        },
      ],
      worker: { service_name: g.row.service_name, version },
      truncated: { spans: 0, logs: 0, attributes: 0 },
    },
  }
}

/**
 * A worker as slow as one on another machine: each answer comes `ms` after its
 * question. Time goes by with `pass`, and with nothing else.
 */
export function slow(w: World, ms: number) {
  let waiting: { at: number; go: () => void }[] = []
  let now = 0
  w.hold = () => new Promise((go) => waiting.push({ at: now + ms, go }))
  /** Lets time go by in steps, with what happens at each. */
  const pass = async (host: TestHost, time: number, each?: (at: number) => Promise<void> | void) => {
    for (let gone = 0; gone < time; gone += 50) {
      await each?.(gone)
      await host.tick(50)
      now += 50
      const due = waiting.filter((x) => x.at <= now)
      waiting = waiting.filter((x) => x.at > now)
      for (const x of due) x.go()
      await host.tick(0)
    }
  }
  return { pass, stop: () => delete w.hold }
}

/** The worker says that a problem changed. */
export async function changed(host: TestHost, id: string, op = 'status'): Promise<void> {
  await host.emitObserved('sentinel::on-group-changed', {
    op,
    group_id: `grp_${id}`,
    status: 'new',
    occurrence_count: 1,
  } as never)
  await host.tick(130)
}

/** An error more, now. */
export function fails(host: TestHost, w: World, id: string): void {
  const g = w.groups[id]
  g.times.push(host.clock)
  g.row.occurrence_count = Number(g.row.occurrence_count) + 1
  g.row.last_seen_ms = host.clock
}

/** An error the worker reads now and that happened at `when`, as those of a backlog. */
export function failedAt(w: World, id: string, when: number): void {
  const g = w.groups[id]
  g.times = [...g.times, when].sort((a, b) => a - b)
  g.row.occurrence_count = Number(g.row.occurrence_count) + 1
  g.row.first_seen_ms = Math.min(Number(g.row.first_seen_ms), when)
  g.row.last_seen_ms = Math.max(Number(g.row.last_seen_ms), when)
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    if (node.type === 'Sheet' && !node.props?.open) return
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
