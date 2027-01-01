/** The team's computers as iii cloud has them: a list, the sizes a new one may have, and what turning one on does. */
import type { Worker } from './fake'
import { answer, at, iso, type Json, NOW } from './world'

const SIZES: [size: string, name: string, memory: number, cpu: number, own: boolean][] = [
  ['small', 'Small', 2, 2, false],
  ['medium', 'Medium', 4, 4, false],
  ['large', 'Large', 8, 4, false],
  ['xlarge', 'Extra large', 16, 4, true],
  ['2xlarge', '2X large', 32, 8, true],
]
export function computer(name: string, more: Json = {}): Json {
  const [size, , memory, cpu, own] = SIZES.find(([s]) => s === (more.size ?? 'medium')) as (typeof SIZES)[number]
  const { by = 'Ana', state = 'running', ...rest } = more
  const mine = by === 'Ana'
  return {
    id: `pc-${name}`,
    name,
    url: `https://${name}.acme.example`,
    engine_url: `wss://${name}.acme.example/_iii/ws`,
    size,
    cpu,
    memory_gib: memory,
    dedicated: own,
    usable_memory_gib: own ? memory - 0.8 : memory,
    disk_gib: 40,
    access: 'owner',
    state,
    ...(by
      ? {
          created_by: {
            id: `user-${String(by).toLowerCase()}`,
            name: by,
            email: `${String(by).toLowerCase()}@acme.example`,
          },
        }
      : {}),
    created_at: iso(at(-20, 9)),
    ...(state === 'running' ? { started_at: iso(at(0, 8, 41)) } : {}),
    can: { open: mine, operate: true, update: mine, delete: true },
    ssh: { host: 'ssh.acme.example', port: 22, user: `${name}-acme`, command: `ssh ${name}-acme@ssh.acme.example` },
    ...rest,
  }
}
export const sizes = (no: Record<string, Json> = {}, disk: Json = {}): Json => ({
  default_size: 'small',
  sizes: SIZES.map(([size, name, memory, cpu, own]) => ({
    size,
    name,
    memory_gib: memory,
    dedicated: own,
    usable_memory_gib: own ? memory - 0.8 : memory,
    cpu_guaranteed: memory / 4,
    cpu,
    available: !no[size],
    ...(no[size] ? { unavailable: no[size] } : {}),
  })),
  disk: { min_gib: 10, max_gib: 500, default_gib: 20, ...disk },
})
export interface Farm {
  computers: Json[]
  most: number | null
  sizes: Json
}
export const farm = (more: Partial<Farm> = {}): Farm => ({
  computers: [
    computer('studio'),
    computer('night-builds', { by: 'Leo', size: 'large', disk_gib: 60, state: 'stopped' }),
  ],
  most: 5,
  sizes: sizes(),
  ...more,
})
const failed = (status: number, code: string, message: string): Json => ({ status, body: { error: { code, message } } })

/** A worker whose team has computers. */
export function giveComputers<W extends Pick<Worker, 'more' | 'cloud'>>(w: W, of: Farm = farm()): W {
  const [read, change] = [w.more['iii-cloud::api'], w.more['iii-cloud::api::write']]
  const refusal = (path: string) => {
    const r = Object.entries(w.cloud.refused).find(([end]) => path.endsWith(end))?.[1]
    return r && failed(r.status, r.code, r.message)
  }
  w.more['iii-cloud::api'] = (p, host) => {
    const path = String(p.path)
    if (/^\/teams\/[^/]+\/computers$/.test(path))
      return (
        refusal(path) ?? {
          status: 200,
          body: { computers: of.computers, ...(of.most === null ? {} : { computer_limit: of.most }) },
        }
      )
    if (path.endsWith('/computer-sizes')) return refusal(path) ?? { status: 200, body: of.sizes }
    return read ? read(p, host) : answer(w.cloud, 'GET', path, (p.query ?? {}) as Json)
  }
  w.more['iii-cloud::api::write'] = (p, host) => {
    const [method, path] = [String(p.method), String(p.path)]
    const turn = /\/computers\/([^/]+)\/(start|stop)$/.exec(path)
    if (!turn && !/\/computers$/.test(path))
      return change ? change(p, host) : answer(w.cloud, method, path, {}, p.idempotency_key, p.body)
    w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.body })
    const no = refusal(path)
    if (no) return no
    if (turn) {
      const c = of.computers.find((x) => x.id === turn[1])
      if (!c) return failed(404, 'NOT_FOUND', 'There is no such computer.')
      if (turn[2] === 'start') Object.assign(c, { state: 'starting', step: 'computer', failure: undefined })
      else Object.assign(c, { state: 'stopping', started_at: undefined })
      return { status: 202, body: c }
    }
    const { name, size, disk_gib, access } = p.body as Json
    if (of.computers.some((c) => c.name === name))
      return failed(409, 'CONFLICT', `Your team already has a computer named ${name}.`)
    const made = computer(String(name), {
      size,
      disk_gib,
      access,
      state: 'creating',
      step: 'machine',
      created_at: iso(NOW),
    })
    of.computers.unshift(made)
    return { status: 201, body: made }
  }
  return w
}
