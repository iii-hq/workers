/** What the workers of courier production are told, and nine versions of it (`/config`). */
import { at, iso, type Json, NOW } from './world'

interface Told {
  key: string
  /** What it is while nobody set it. */
  from: unknown
  source: 'default' | 'manifest' | 'managed'
  applies: string
}
type Set = [worker: string, key: string, value: unknown]
export interface Configured {
  workers: { name: string; origin: string; fields: Told[] }[]
  versions: { number: number; status: string; by: string; at: number; set: Set[] }[]
  draft: Set[]
}
const told = (key: string, from: unknown, applies = 'live', source: Told['source'] = 'default'): Told => ({
  key,
  from,
  source,
  applies,
})

export const configured = (): Configured => ({
  workers: [
    {
      name: 'http',
      origin: 'registry',
      fields: [
        told('timeout_ms', 5000),
        told('cors.max_age_s', 600),
        told('port', 3111, 'restart:app', 'managed'),
        told('cors.allowed_origins', ['https://courier.acme.example'], 'live', 'manifest'),
      ],
    },
    { name: 'api', origin: 'path', fields: [told('eta.refresh_s', 60), told('page_size', 50, 'restart:app')] },
    {
      name: 'notify',
      origin: 'path',
      fields: [
        told('near_km', 5, 'restart:app'),
        told('quiet', false),
        told('greeting', 'Your parcel is near'),
        told('push.api_key', 'sk_kept-in-the-cloud'),
      ],
    },
  ],
  versions: [
    { number: 1, status: 'good', by: 'Ana', at: at(-30, 10), set: [['http', 'timeout_ms', 10000]] },
    { number: 2, status: 'good', by: 'Leo', at: at(-26, 11), set: [['notify', 'near_km', 3]] },
    { number: 3, status: 'good', by: 'Mira', at: at(-22, 9), set: [['notify', 'greeting', 'Almost there']] },
    {
      number: 4,
      status: 'good',
      by: 'Ana',
      at: at(-19, 16),
      set: [
        ['http', 'cors.max_age_s', 3600],
        ['api', 'page_size', 100],
      ],
    },
    { number: 5, status: 'good', by: 'Mira', at: at(-12, 14), set: [['api', 'eta.refresh_s', 30]] },
    { number: 6, status: 'failed', by: 'Leo', at: at(-8, 18), set: [['api', 'page_size', 100000]] },
    { number: 7, status: 'good', by: 'Leo', at: at(-8, 19), set: [['notify', 'near_km', 4]] },
    { number: 8, status: 'good', by: 'Leo', at: at(-3, 12), set: [['notify', 'near_km', 2]] },
    { number: 9, status: 'good', by: 'Ana', at: at(-1, 15), set: [['http', 'timeout_ms', 8000]] },
  ],
  draft: [],
})

const failed = (status: number, code: string, message: string): Json => ({ status, body: { error: { code, message } } })
const found = (set: Set[], worker: string, key: string) => set.filter((s) => s[0] === worker && s[1] === key).pop()

/** What a version is made of: every good one before it, and itself. */
function at_(c: Configured, n: number): Set[] {
  return c.versions.filter((v) => v.number === n || (v.number < n && v.status !== 'failed')).flatMap((v) => v.set)
}
const inUse = (c: Configured) => [...c.versions].reverse().find((v) => v.status !== 'failed')?.number ?? 0
const valueAt = (c: Configured, set: Set[], worker: string, key: string): unknown => {
  const f = c.workers.find((w) => w.name === worker)?.fields.find((x) => x.key === key)
  const s = found(set, worker, key)
  return s && s[2] !== null ? s[2] : f?.from
}
const every = (c: Configured) => c.workers.flatMap((w) => w.fields.map((f) => [w.name, f.key] as const))
const differ = (c: Configured, from: Set[], to: Set[]) =>
  every(c).flatMap(([worker, key]) => {
    const [before, after] = [valueAt(c, from, worker, key), valueAt(c, to, worker, key)]
    return JSON.stringify(before) === JSON.stringify(after) ? [] : [{ worker, key, before, after }]
  })

function view(c: Configured): Json {
  const now = at_(c, inUse(c))
  return {
    version: inUse(c),
    draft_changed: c.draft.length > 0,
    source_commit: null,
    workers: c.workers.map((w) => ({
      name: w.name,
      origin: w.origin,
      role: w.origin === 'path' ? 'code' : 'http',
      fields: w.fields.map((f) => {
        // Where the draft has it from, as iii cloud says it: the draft is what a person edits.
        const s = found([...now, ...c.draft], w.name, f.key)
        return {
          key: f.key,
          value: valueAt(c, now, w.name, f.key),
          draft: valueAt(c, [...now, ...c.draft], w.name, f.key),
          source: s && s[2] !== null ? 'ui' : f.source,
          editable: f.source === 'default',
          applies: f.applies,
        }
      }),
    })),
  }
}
const versionOf = (c: Configured, v: Configured['versions'][number]): Json => ({
  number: v.number,
  status: v.status,
  deployment_id: null,
  applied_by: `user-${v.by.toLowerCase()}`,
  applied_at: iso(v.at),
  restarts: restarts(c, v.set),
})
const restarts = (c: Configured, set: Set[]) => [
  ...new Set(
    set.flatMap(([worker, key]) => {
      const a = c.workers.find((w) => w.name === worker)?.fields.find((f) => f.key === key)?.applies ?? ''
      return a.startsWith('restart:') ? a.slice(8).split(',') : []
    }),
  ),
]

/** The part of iii cloud under `/config`; `what` is the path after it. */
export function answerConfig(c: Configured, method: string, what: string, query: Json, body: Json, by = 'Ana'): Json {
  const ok = (b: unknown): Json => ({ status: 200, body: b })
  if (method === 'GET' && !what) return ok(view(c))
  if (method === 'GET' && what === '/versions')
    return ok({ versions: [...c.versions].reverse().map((v) => versionOf(c, v)) })
  const diff = /^\/versions\/(\d+)\/diff$/.exec(what)
  if (diff) {
    const to = Number(diff[1])
    const from = Number(
      query.against ?? [...c.versions].reverse().find((v) => v.number < to && v.status !== 'failed')?.number ?? 0,
    )
    return ok({ from, to, changes: differ(c, at_(c, from), at_(c, to)) })
  }
  if (method === 'PATCH' && what === '/draft') {
    const workers = body.workers as Record<string, Record<string, unknown>>
    for (const [w, fields] of Object.entries(workers))
      for (const [key, value] of Object.entries(fields)) {
        const f = c.workers.find((x) => x.name === w)?.fields.find((x) => x.key === key)
        if (!f || f.source !== 'default') return failed(422, 'INVALID', `workers.${w}.${key} is not set here.`)
        if (value !== null && typeof value !== typeof f.from)
          return failed(422, 'INVALID', `workers.${w}.${key} must be a ${typeof f.from}.`)
        c.draft = c.draft.filter((s) => s[0] !== w || s[1] !== key)
        if (JSON.stringify(value) !== JSON.stringify(valueAt(c, at_(c, inUse(c)), w, key)))
          c.draft.push([w, key, value])
      }
    c.draft = c.draft.filter(([w, key]) =>
      differ(c, at_(c, inUse(c)), [...at_(c, inUse(c)), ...c.draft]).some((d) => d.worker === w && d.key === key),
    )
    return ok(view(c))
  }
  const restore = /^\/versions\/(\d+)\/restore$/.exec(what)
  if (method === 'POST' && (what === '/apply' || restore)) {
    if (body.expected_version !== inUse(c)) return failed(409, 'CONFLICT', 'The config changed since you opened it.')
    const set: Set[] = restore
      ? differ(c, at_(c, inUse(c)), at_(c, Number(restore[1]))).map((d) => [d.worker, d.key, d.after])
      : c.draft
    const number = (c.versions[c.versions.length - 1]?.number ?? 0) + 1
    c.versions.push({ number, status: 'pending', by, at: NOW, set })
    if (!restore) c.draft = []
    return ok(versionOf(c, c.versions[c.versions.length - 1]))
  }
  return failed(404, 'NOT_FOUND', 'There is no such thing.')
}
