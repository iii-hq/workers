// What the Resources tab draws, as functions of `GET /resources` (no password is ever in it): how the list groups
// (managed Postgres by server, database and schema; the other kinds by kind), each resource's state and who it
// serves, the names its workers read, and the facts of a reading. Mirrors the console's `resources/*` (postgres.ts,
// row.tsx, usage.tsx) without its UI.

import type { CloudResource, PostgresTier, ResourceKind } from './types'

type Preset = NonNullable<CloudResource['credential_options']>[number]['preset']

/** An alias this environment binds to a database: its own login (`credential`), that login's preset and schema. */
export type Connection = { alias: string; credential: string; preset?: Preset; schema: string }
/** A schema of a database: what it holds (when read per schema) and the connections whose login works in it. */
export type Schema = { name: string; bytes?: number; connections: Connection[] }
/** A managed Postgres database: one item of the list per alias it binds, made one. */
export type Database = {
  /** The first item, named after the database (`name`). */
  resource: CloudResource
  name: string
  connections: Connection[]
  /** `public` first, then by name. */
  schemas: Schema[]
}
export type Server = { tier: PostgresTier; databases: Database[] }

/** A database this page groups: a managed Postgres that exists (a request has no tier nor schema yet). */
export const grouped = (r: CloudResource) => r.kind === 'database' && r.mode === 'managed' && r.status !== 'planned'

const bySchema = (a: string, b: string) => (a === 'public' ? -1 : b === 'public' ? 1 : a.localeCompare(b))

/** The alias a database is known by: `primary` when it is one of the connections in `public`, else the first by name. */
function nameOf(connections: Connection[], fallback: string) {
  const own = connections.filter((c) => c.schema === 'public').map((c) => c.alias)
  for (const aliases of [own, connections.map((c) => c.alias)]) {
    if (aliases.includes('primary')) return 'primary'
    const [first] = [...aliases].sort()
    if (first) return first
  }
  return fallback
}

function databaseOf(items: CloudResource[], envId: string): Database {
  const [first] = items
  const logins = first.credential_options ?? []
  const loginOf = (id: string) => logins.find((c) => c.id === id)
  const connections: Connection[] = (first.bindings ?? [])
    .filter((b) => b.environment_id === envId)
    .map((b) => ({
      alias: b.alias,
      credential: b.credential_id,
      preset: loginOf(b.credential_id)?.preset,
      schema: loginOf(b.credential_id)?.schema ?? 'public',
    }))
    .sort((a, b) => a.alias.localeCompare(b.alias))
  const read = first.reading?.schemas ?? []
  const names = new Set(['public', ...logins.flatMap((c) => (c.schema ? [c.schema] : [])), ...read.map((s) => s.name)])
  const schemas = [...names].sort(bySchema).map((name) => ({
    name,
    bytes: read.find((s) => s.name === name)?.bytes,
    connections: connections.filter((c) => c.schema === name),
  }))
  const name = nameOf(connections, first.alias)
  return { resource: { ...first, alias: name }, name, connections, schemas }
}

/** The list as the page shows it: the managed Postgres databases (one each, in the list's order) and the rest as they are. */
export function databasesOf(list: CloudResource[], envId: string) {
  const items = new Map<string, CloudResource[]>()
  const rest: CloudResource[] = []
  for (const r of list) {
    if (!grouped(r)) rest.push(r)
    else items.set(r.id, [...(items.get(r.id) ?? []), r])
  }
  return { databases: [...items.values()].map((of) => databaseOf(of, envId)), rest }
}

/** The servers of `databases`: the Shared one first, then the project's Dedicated cluster; none empty. */
export const serversOf = (databases: Database[]): Server[] =>
  (['shared', 'dedicated'] as const)
    .map((tier) => ({ tier, databases: databases.filter((d) => (d.resource.tier ?? 'shared') === tier) }))
    .filter((s) => s.databases.length > 0)

/** The kinds the table groups the rest by, in order, with a group's title. */
export const KIND_GROUPS: { kind: ResourceKind; title: string; noun: string }[] = [
  { kind: 'storage', title: 'Storage', noun: 'bucket' },
  { kind: 'queue', title: 'RabbitMQ', noun: 'queue' },
  { kind: 'state', title: 'Redis', noun: 'cache' },
  { kind: 'database', title: 'Other databases', noun: 'other database' },
]
export const KIND_NAME: Record<ResourceKind, string> = {
  database: 'Postgres',
  storage: 'Storage',
  queue: 'RabbitMQ',
  state: 'Redis',
}

/** A login at this share of its connection limit is near being refused. */
export const NEAR = 80
export const shareOf = (r: NonNullable<CloudResource['reading']>) =>
  r.busiest_login ? Math.round((r.busiest_login.connections / r.busiest_login.limit) * 100) : undefined

/** The usage sample reads a managed database, queue or bucket that is ready or unused (a Redis never; an external one never). */
export const readable = (r: CloudResource) =>
  r.reading !== undefined &&
  r.mode === 'managed' &&
  (r.status === 'ready' || r.status === 'unused') &&
  (r.kind === 'database' || r.kind === 'queue' || r.kind === 'storage')

export const nearLimit = (r: CloudResource) => readable(r) && !!r.reading && (shareOf(r.reading) ?? 0) >= NEAR

/** Whether it needs the person: unused, waiting for a deployment, failed, read-only, an external one missing a value, or near its connection limit. */
export const needsAttention = (r: CloudResource) =>
  (r.mode === 'managed' && (r.status === 'unused' || r.status === 'planned')) ||
  r.status === 'failed' ||
  (r.kind === 'database' && !!r.read_only_since) ||
  (r.mode === 'external' &&
    r.status === 'ready' &&
    r.connection.some((c) => c.status === 'missing' && c.required !== false)) ||
  nearLimit(r)

export type Filter = 'all' | 'managed' | 'attention' | 'external'
export const FILTERS: { value: Filter; label: string; keep: (r: CloudResource) => boolean }[] = [
  { value: 'all', label: 'All', keep: () => true },
  { value: 'managed', label: 'Managed', keep: (r) => r.mode === 'managed' },
  { value: 'attention', label: 'Needs attention', keep: needsAttention },
  { value: 'external', label: 'External', keep: (r) => r.mode === 'external' },
]

export type Tone = 'ok' | 'warn' | 'alert' | 'info' | 'idle'
const STATUS: Record<CloudResource['status'], [Tone, string]> = {
  planned: ['info', 'Planned'],
  provisioning: ['info', 'Creating'],
  ready: ['ok', 'Ready'],
  unused: ['warn', 'Unused'],
  deleting: ['warn', 'Deleting'],
  deleted: ['idle', 'Deleted'],
  failed: ['alert', 'Failed'],
}
/** A state in a tone and a word; an external one is Ready when its required values are set, a read-only database says so. */
export function stateOf(r: CloudResource): [Tone, string] {
  if (r.mode === 'external' && r.status === 'ready')
    return r.connection.some((c) => c.status === 'missing' && c.required !== false)
      ? ['alert', 'Connection missing']
      : ['idle', 'Connection set']
  if (r.kind === 'database' && r.read_only_since && (r.status === 'ready' || r.status === 'unused'))
    return ['warn', 'Read-only']
  return STATUS[r.status]
}

/** The names a managed resource's connection comes as (alias upper-cased, `-` as `_`): what a worker's `environment:` reads. */
export function connectionNames(kind: ResourceKind, alias: string): string[] {
  const a = alias.toUpperCase().replaceAll('-', '_')
  switch (kind) {
    case 'database':
      return [`DATABASE_${a}_URL`, `DATABASE_${a}_DIRECT_URL`]
    case 'storage':
      return ['BUCKET', 'REGION', 'ENDPOINT', 'ACCESS_KEY_ID', 'SECRET_ACCESS_KEY'].map((s) => `STORAGE_${a}_${s}`)
    case 'queue':
      return ['QUEUE_URL']
    case 'state':
      return ['STATE_URL']
  }
}

/** The one name a row says it is read by: an external one's first value (`+n`), a bucket's `STORAGE_X_*`, else the URL. */
export function viaOf(r: CloudResource): string | undefined {
  if (r.mode === 'external') {
    const [first, ...rest] = r.connection.map((c) => c.name)
    return first ? `${first}${rest.length ? ` +${rest.length}` : ''}` : undefined
  }
  if (r.kind === 'storage') return `STORAGE_${r.alias.toUpperCase().replaceAll('-', '_')}_*`
  return connectionNames(r.kind, r.alias)[0]
}

/** What it runs on, under its name. */
export function engineOf(r: CloudResource): string {
  if (r.mode === 'external') return 'External · managed by you'
  switch (r.kind) {
    case 'database':
      return [`${r.tier ?? 'shared'} tier`, r.size].filter(Boolean).join(' · ')
    case 'storage':
      return 'S3-compatible bucket'
    case 'queue':
      return 'RabbitMQ vhost · durable'
    case 'state':
      return 'Valkey 8.1 · Redis-compatible'
  }
}

/** The page's lead: "1 Postgres server with 2 databases and 4 schemas · 1 bucket · 1 queue". */
export function inventory(servers: Server[], databases: Database[], rest: CloudResource[]): string {
  const n = (count: number, one: string, many = `${one}s`) => `${count} ${count === 1 ? one : many}`
  const schemas = databases.reduce((sum, d) => sum + d.schemas.length, 0)
  const postgres =
    servers.length > 0 &&
    `${n(servers.length, 'Postgres server')} with ${n(databases.length, 'database')} and ${n(schemas, 'schema')}`
  const kinds = KIND_GROUPS.flatMap(({ kind, noun }) => {
    const count = rest.filter((r) => r.kind === kind).length
    return count === 0 ? [] : [n(count, kind === 'database' && servers.length === 0 ? 'database' : noun)]
  })
  return [postgres, ...kinds].filter(Boolean).join(' · ')
}

/** `1.6 GiB`, `812 bytes`. */
export function size(n: number): string {
  if (n < 1024) return `${n} ${n === 1 ? 'byte' : 'bytes'}`
  const [unit, base] = n < 2 ** 20 ? ['KiB', 2 ** 10] : n < 2 ** 30 ? ['MiB', 2 ** 20] : ['GiB', 2 ** 30]
  const v = n / (base as number)
  return `${v < 10 ? v.toFixed(1).replace(/\.0$/, '') : Math.round(v)} ${unit}`
}

/** What a rotation of one login is doing, in words (the state the API reports; `stalled` is two things). */
export function rotationWords(rotation: NonNullable<CloudResource['rotation']>): string {
  switch (rotation.state) {
    case 'delivering':
      return 'Delivering the new login'
    case 'delivered':
      return 'Rotating: the old login is still valid'
    case 'stalled':
      return rotation.delivery_done
        ? 'Stalled: something still holds the old login'
        : 'Stalled: the new login was not delivered'
    case 'done':
      return 'Rotated'
  }
}

/** A force revoke is offered only when the delivery is done and the rotation is stalled (the API refuses it otherwise). */
export const canForce = (r: CloudResource) => r.rotation?.state === 'stalled' && r.rotation.delivery_done

/** The alias a schema is added on: the owner login in `public` the plan does not place in another's database (`placed`: the plan's aliases). */
export function anchorOf(
  d: Database,
  placed: { alias: string; placement?: string; anchor?: string }[] = [],
): string | undefined {
  if (!['ready', 'provisioning'].includes(d.resource.status)) return undefined
  const here = new Set(d.connections.map((c) => c.alias))
  const named = placed.find((p) => here.has(p.alias) && p.anchor)?.anchor
  if (named) return named
  const dependent = new Set(
    placed.filter((p) => p.placement === 'same' || p.placement === 'schema').map((p) => p.alias),
  )
  const owners = d.connections.filter((c) => c.schema === 'public' && c.preset === 'owner' && !dependent.has(c.alias))
  return owners.length > 0 ? nameOf(owners, owners[0].alias) : undefined
}

/** What `ResourceAlias` accepts (the OpenAPI pattern); a schema's name also may not be Postgres's own. */
export const ALIAS = /^[a-z][a-z0-9_]{0,29}$/
export const POSTGRES_OWN = (alias: string) =>
  alias === 'public' || alias === 'information_schema' || alias.startsWith('pg_')

/** `my-app.iii.cloud`: an origin without its scheme. */
const host = (origin: string) => origin.replace(/^https?:\/\//, '')

/** What happens to its data, in one line: who shares a database, a bucket's CORS rule, what a queue or a cache keeps, when a leaving one is purged. `others`: the other environments bound to it. */
export function dataOf(r: CloudResource, others: string[]): string {
  if (r.status === 'deleting' || r.status === 'deleted')
    return r.delete_after
      ? `Kept until ${new Date(r.delete_after).toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })}, then purged`
      : 'Access disabled'
  if (r.mode === 'external') return "iii cloud doesn't back it up"
  if (r.status === 'unused') return 'Keeps its data until you delete it'
  switch (r.kind) {
    case 'database':
      return [others.length ? `Shared with ${others.join(', ')}` : '', 'platform recovery 7 days']
        .filter(Boolean)
        .join(' · ')
        .replace(/^./, (c) => c.toUpperCase())
    case 'storage': {
      const cors = r.cors_origins
      if (cors === null) return "CORS this environment's address"
      if (cors.length === 0) return 'No CORS rule'
      return `CORS ${host(cors[0])}${cors.length > 1 ? ` +${cors.length - 1}` : ''}`
    }
    case 'queue':
      return 'No backup · one copy on disk'
    case 'state':
      return 'Copied daily · kept 7 days'
  }
}

const num = (n: number) => n.toLocaleString('en-US')

/** The latest reading in a row: the figure that matters first, the next beside it; what is not read says why. */
export function readingOf(r: CloudResource): { main: string; side?: string; warn?: boolean } {
  if (r.status === 'planned') return { main: 'created by the next deployment' }
  if (r.status === 'provisioning') return { main: 'being created' }
  if (r.status === 'failed') return { main: 'not created' }
  if (r.status === 'deleting' || r.status === 'deleted') return { main: 'access disabled' }
  if (r.mode === 'external') return { main: '—' }
  if (r.kind === 'state')
    return { main: r.memory_mib != null ? `${r.memory_mib} MiB memory` : 'no size to set', side: 'not read' }
  if (!readable(r)) return { main: '—' }
  const g = r.reading
  if (!g) return { main: 'not read yet' }
  if (r.kind === 'database')
    return {
      main: g.busiest_login
        ? `${g.busiest_login.connections} of ${g.busiest_login.limit} connections`
        : `${num(g.connections ?? 0)} ${g.connections === 1 ? 'connection' : 'connections'}`,
      side: size(g.bytes),
      warn: (shareOf(g) ?? 0) >= NEAR,
    }
  if (r.kind === 'queue')
    return { main: `${num(g.messages_ready ?? 0)} ready`, side: `${num(g.messages_unacknowledged ?? 0)} unacked` }
  return {
    main: size(g.bytes),
    side: g.objects != null ? `${num(g.objects)} ${g.objects === 1 ? 'object' : 'objects'}` : undefined,
  }
}
