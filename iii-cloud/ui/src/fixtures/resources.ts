// The Resources tab's board: a managed Postgres on the Shared server with two connections (one in its own schema),
// a bucket, a queue and a cache, an unused bucket, a failed one and the person's own database. No password anywhere:
// the API never sends one.
import type { CloudResource, ResourceList } from '../types'
import { apiPath, ENV } from './base'

const iso = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
const OTHER = '7c2d9e1f-3a4b-4c5d-8e6f-0a1b2c3d4e5f'

const common: Pick<
  CloudResource,
  | 'size'
  | 'backup_retention_days'
  | 'cors_origins'
  | 'connection'
  | 'credentials'
  | 'snapshot'
  | 'delete_after'
  | 'created_at'
> = {
  size: null,
  backup_retention_days: null,
  cors_origins: null,
  connection: [],
  credentials: null,
  snapshot: null,
  delete_after: null,
  created_at: iso(60 * 30),
}

export const pg: CloudResource = {
  ...common,
  id: 'res-db',
  kind: 'database',
  alias: 'primary',
  mode: 'managed',
  status: 'ready',
  used_by: ['api', 'billing'],
  size: 'small',
  tier: 'shared',
  backup_retention_days: 7,
  connection: [{ name: 'DATABASE_PRIMARY_URL', status: 'set', source: 'manifest' }],
  credentials: { rotated_at: iso(60 * 24 * 3), rotating: false },
  credential_options: [
    { id: 'cred-owner', preset: 'owner', status: 'ready', schema: null },
    { id: 'cred-audit', preset: 'owner', status: 'ready', schema: 'audit' },
  ],
  bindings: [
    { environment_id: ENV.id, alias: 'primary', credential_id: 'cred-owner' },
    { environment_id: ENV.id, alias: 'audit_log', credential_id: 'cred-audit' },
    { environment_id: OTHER, alias: 'primary', credential_id: 'cred-owner' },
  ],
  rotation: null,
  reading: {
    read_at: iso(2),
    bytes: 48_234_496,
    connections: 7,
    busiest_login: { connections: 5, limit: 25 },
    messages_ready: null,
    messages_unacknowledged: null,
    objects: null,
    schemas: [
      { name: 'audit', bytes: 1_048_576 },
      { name: 'public', bytes: 41_943_040 },
    ],
  },
}

export const uploads: CloudResource = {
  ...common,
  id: 'res-uploads',
  kind: 'storage',
  alias: 'uploads',
  mode: 'managed',
  status: 'ready',
  used_by: ['api'],
  backup_retention_days: 7,
  cors_origins: ['https://my-app.iii.cloud'],
  credentials: { rotated_at: null, rotating: false },
  reading: {
    read_at: iso(120),
    bytes: 3_145_728,
    connections: null,
    busiest_login: null,
    messages_ready: null,
    messages_unacknowledged: null,
    objects: 42,
  },
}

export const queue: CloudResource = {
  ...common,
  id: 'res-queue',
  kind: 'queue',
  alias: 'default',
  mode: 'managed',
  status: 'ready',
  used_by: ['api', 'billing'],
  credentials: { rotated_at: null, rotating: false },
  reading: {
    read_at: iso(2),
    bytes: 0,
    connections: null,
    busiest_login: null,
    messages_ready: 12,
    messages_unacknowledged: 3,
    objects: null,
  },
}

export const cache: CloudResource = {
  ...common,
  id: 'res-cache',
  kind: 'state',
  alias: 'default',
  mode: 'managed',
  status: 'ready',
  used_by: ['api'],
  memory_mib: 256,
  backup_retention_days: 7,
}

export const unused: CloudResource = {
  ...common,
  id: 'res-exports',
  kind: 'storage',
  alias: 'exports',
  mode: 'managed',
  status: 'unused',
  used_by: [],
  backup_retention_days: 7,
  reading: null,
}

export const external: CloudResource = {
  ...common,
  id: 'res-supabase',
  kind: 'database',
  alias: 'supabase',
  mode: 'external',
  status: 'ready',
  used_by: ['api'],
  connection: [
    { name: 'DATABASE_SUPABASE_URL', status: 'set', source: 'manifest' },
    { name: 'DATABASE_SUPABASE_DIRECT_URL', status: 'missing', source: 'manifest', required: false },
  ],
}

export const board: ResourceList = { resources: [pg, uploads, queue, cache, unused, external] }

export const resourcesAnswers = (envId: string = ENV.id): Record<string, unknown> => ({
  [apiPath('/resources', envId)]: board,
  // The plan is read when + Schema opens: it names no placement here, so the owner login of `public` is the anchor.
  [apiPath('/plan', envId)]: { plan: { resources: [] } },
})
