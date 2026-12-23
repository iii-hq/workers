/** The machines of courier, as `/machines` says them, and what changing them does. */
import type { Json } from './world'

export interface Built {
  version: number
  status: string
  engine: Json
  groups: { name: string; workers: string[]; current: string[] | null; size: string; runs: string | null; more: Json }[]
  sizes: string[]
}
const group = (name: string, workers: string[], size = '0.5x', more: Json = {}) => ({
  name,
  workers,
  current: workers,
  size,
  runs: size,
  more,
})
export const built = (): Record<string, Built> => ({
  'cour-prod': {
    version: 1,
    status: 'running',
    engine: { status: 'ready', version: '0.28.1', restarted_at: null },
    groups: [
      group('app', ['api', 'notify']),
      group('live', ['tracker']),
      group('iii', ['http', 'database', 'state'], '0.5x', { platform: true }),
      group('iii-cron', ['cron'], '0.25x', { platform: true, fixed_reason: 'cron' }),
    ],
    sizes: ['0.25x', '0.5x', '1x', '2x', '4x'],
  },
  'cour-stg': {
    version: 1,
    status: 'stopped',
    engine: { status: 'stopped', version: '0.28.1', restarted_at: null },
    groups: [{ ...group('app', ['api', 'notify']), current: null, runs: null }],
    sizes: ['0.25x', '0.5x', '1x', '2x', '4x'],
  },
})
const tag = (b: Built) => String(b.version).padStart(16, '0')
const groupOf = (g: Built['groups'][number]): Json => ({
  name: g.name,
  workers: g.workers,
  current_workers: g.current,
  size: g.size,
  effective_size: g.runs,
  operation: null,
  replicas: { current: g.current ? 1 : 0 },
  fixed_reason: null,
  pending: false,
  ...g.more,
})
export const machinesOf = (b: Built, serves: string | null): Json => ({
  status: b.status,
  current_deployment_id: b.status === 'running' ? serves : null,
  engine: b.engine,
  groups: b.groups.map(groupOf),
  groups_version: tag(b),
  limits: { groups: 3, sizes: b.sizes, default_size: '0.5x' },
})

/** PATCH of a group, as iii cloud takes it. */
export function changeGroup(b: Built, name: string, body: Json, match: unknown): Json {
  const failed = (status: number, code: string, message: string): Json => ({
    status,
    body: { error: { code, message } },
  })
  const g = b.groups.find((x) => x.name === name)
  if (!g) return failed(404, 'NOT_FOUND', 'There is no such group.')
  if (match && match !== tag(b)) return failed(409, 'CONFLICT', 'Machines changed since you opened this form.')
  if (typeof body.size === 'string') {
    g.size = body.size
    g.more.operation = { generation: 'a', state: 'applying', requested_size: body.size, applied_size: null }
  }
  if (Array.isArray(body.workers)) {
    for (const other of b.groups) other.workers = other.workers.filter((w) => !(body.workers as string[]).includes(w))
    g.workers = body.workers as string[]
  }
  b.version++
  return { status: 200, body: { applies: body.size ? 'live' : 'next_deployment', group: groupOf(g) } }
}

/** What courier production keeps. */
export const kept = (now: string, copy: string | null = null): Json[] => {
  const one = (id: string, kind: string, used: string[], more: Json = {}): Json => ({
    id: `store-${id}`,
    kind,
    alias: id,
    mode: 'managed',
    status: 'ready',
    used_by: used,
    size: null,
    backup_retention_days: kind === 'database' ? 7 : null,
    cors_origins: null,
    connection: [],
    credentials: { rotated_at: null, rotating: false },
    snapshot: { last_at: copy },
    delete_after: null,
    created_at: '2026-09-20T12:00:00Z',
    reading: null,
    ...more,
  })
  const reading = (more: Json): Json => ({
    read_at: now,
    bytes: 0,
    connections: null,
    busiest_login: null,
    messages_ready: null,
    messages_unacknowledged: null,
    objects: null,
    ...more,
  })
  return [
    one('main', 'database', ['api', 'database'], {
      reading: reading({ bytes: 640 * 1024 ** 2, connections: 11, busiest_login: { connections: 9, limit: 20 } }),
    }),
    one('default', 'state', ['tracker', 'state'], { memory_mib: 128, memory_kept: false }),
  ]
}
