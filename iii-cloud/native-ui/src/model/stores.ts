/** What an environment keeps (`/resources`): databases, files, queues and what is held in memory. */

import { among, each, num, obj, str, strs, time } from './api'

export interface Store {
  id: string
  kind: 'database' | 'storage' | 'queue' | 'state'
  alias: string
  /** Somebody else's machine: nothing is known of it but its name. */
  external: boolean
  status: string
  usedBy: readonly string[]
  /** What it holds, when it was last read; null: it never was. */
  read: {
    at: number
    bytes: number
    sessions: number | null
    /** The login nearest to its own limit. */
    login: { open: number; limit: number } | null
    waiting: number | null
    taken: number | null
    files: number | null
  } | null
  /** The memory of what is kept in memory, in bytes. */
  memory: number | null
  /** Since when it takes nothing more. */
  readOnly: number | null
  copy: { at: number | null; days: number | null }
  rotated: number | null
  rotating: boolean
}

export function readStores(raw: unknown): Store[] | null {
  if (!Array.isArray(obj(raw)?.resources)) return null
  return each(obj(raw)?.resources, (r) => {
    const [id, kind] = [str(r.id), among(r.kind, ['database', 'storage', 'queue', 'state'] as const)]
    if (!id || !kind || r.status === 'deleted') return null
    const reading = obj(r.reading)
    const [at, login, mib] = [time(reading?.read_at), obj(reading?.busiest_login), num(r.memory_mib)]
    const credentials = obj(r.credentials)
    return {
      id,
      kind,
      alias: str(r.alias) ?? 'default',
      external: r.mode === 'external',
      status: str(r.status) ?? '',
      usedBy: strs(r.used_by),
      read:
        reading && at !== null
          ? {
              at,
              bytes: num(reading.bytes) ?? 0,
              sessions: num(reading.connections),
              login:
                login && num(login.limit)
                  ? { open: num(login.connections) ?? 0, limit: num(login.limit) as number }
                  : null,
              waiting: num(reading.messages_ready),
              taken: num(reading.messages_unacknowledged),
              files: num(reading.objects),
            }
          : null,
      memory: mib === null ? null : mib * 1024 * 1024,
      readOnly: time(r.read_only_since),
      copy: { at: time(obj(r.snapshot)?.last_at), days: num(r.backup_retention_days) },
      rotated: time(credentials?.rotated_at),
      rotating: credentials?.rotating === true,
    }
  })
}

const KIND: Record<Store['kind'], string> = { database: 'Postgres', storage: 'Files', queue: 'Queue', state: 'Redis' }
/** `Postgres`; with its own name where there are two of a kind. */
export const storeName = (s: Store, all: readonly Store[]): string =>
  all.filter((x) => x.kind === s.kind).length > 1 ? `${KIND[s.kind]} ${s.alias}` : KIND[s.kind]
