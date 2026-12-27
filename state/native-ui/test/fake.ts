/**
 * A fake state worker behind the test host: scopes of keys that the calls read
 * and change the way state/src does (byte order of keys, pages with a cursor,
 * the ops this app sends, an event for each write), a way to write as somebody
 * else, and a way to hold a call open or to make it fail.
 */

import { createTestHost, type Env, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
type Payload = Record<string, any>

export const NOW = Date.UTC(2026, 11, 20, 14, 0, 0)
export const MIN = 60_000

const bytes = new TextEncoder()
const byteOrder = (a: string, b: string) => Buffer.compare(bytes.encode(a), bytes.encode(b))
const clone = <T>(value: T): T => structuredClone(value)

export class FakeState {
  scopes = new Map<string, Map<string, Json>>()
  /** Keys whose value the worker would not send: their size. */
  large = new Map<string, number>()
  host: TestHost | null = null
  /** What each call asked, and when. */
  asked: { fn: string; payload: Payload; at: number }[] = []
  /** Answers by function (without `state::`) that win over the fake's own. */
  overrides: Record<string, (payload: Payload) => unknown> = {}
  /** Who listens to a key (`scope/key`), as the worker answers it. null: a worker that has no such function. */
  listeners: Record<string, Payload[]> | null = {}
  /** Runs before an update is applied: somebody else writing at the same moment. */
  before: (() => void) | null = null
  /** Whether the worker says the place of each change. A Redis user without the clock has none. */
  ordered = true
  private clock = NOW * 1000
  /** Keys asked by name that one answer has room for. */
  sent = 500
  private held: { fn: string; go: () => void; fail: (err: Error) => void }[] = []
  private holding = new Set<string>()

  put(scope: string, values: Record<string, Json>): this {
    const keys = this.scopes.get(scope) ?? new Map<string, Json>()
    this.scopes.set(scope, keys)
    for (const key of Object.keys(values)) keys.set(key, clone(values[key]))
    return this
  }

  get(scope: string, key: string): Json | undefined {
    return this.scopes.get(scope)?.get(key)
  }

  /** The calls of `fn` so far. */
  calls(fn: string): Payload[] {
    return this.asked.filter((call) => call.fn === `state::${fn}`).map((call) => call.payload)
  }

  /** The reads of keys by name so far, the ones of `key` when asked. */
  reads(key?: string): Payload[] {
    return this.calls('entries').filter((p) => p.keys && (key === undefined || p.keys.includes(key)))
  }

  /** The next calls of `fn` wait for `release`. */
  hold(fn: string): void {
    this.holding.add(`state::${fn}`)
  }
  async release(fn: string, err?: Error): Promise<void> {
    this.holding.delete(`state::${fn}`)
    const mine = this.held.filter((call) => call.fn === `state::${fn}`)
    this.held = this.held.filter((call) => call.fn !== `state::${fn}`)
    for (const call of mine) err ? call.fail(err) : call.go()
    await this.host?.settle()
  }

  /** Somebody else writes (undefined: deletes), and the change is told. */
  async write(scope: string, key: string, value: Json | undefined, by: string | null = 'shop::worker'): Promise<void> {
    await this.tell(this.change(scope, key, value, by))
  }

  change(scope: string, key: string, value: Json | undefined, by: string | null): Payload {
    const old = this.get(scope, key)
    if (value === undefined) this.scopes.get(scope)?.delete(key)
    else this.put(scope, { [key]: value })
    return {
      type: 'state',
      event_type: value === undefined ? 'state:deleted' : old === undefined ? 'state:created' : 'state:updated',
      scope,
      key,
      old_value: old ?? null,
      new_value: value === undefined ? null : clone(value),
      ...(by ? { writer: { function_id: by, worker_name: by.split('::')[0] } } : {}),
      ...this.place(1),
    }
  }

  /** Its clock goes back, as after a restart. */
  setBack(micros: number): void {
    this.clock -= micros
  }

  /** Where the store is now, `step` changes on. */
  private place(step: number): { order?: number } {
    this.clock += step
    return this.ordered ? { order: this.clock } : {}
  }

  async tell(event: Payload): Promise<void> {
    await this.host?.emitObserved('state::on-changed', event as Json)
  }

  handlers(): TestHostOptions['calls'] {
    const out: Record<string, (payload: Json) => unknown> = {}
    for (const name of ['scopes', 'entries', 'list_keys', 'update', 'compare-and-set', 'delete', 'watchers']) {
      const fn = `state::${name}`
      out[fn] = (payload) => {
        const p = (payload ?? {}) as Payload
        this.asked.push({ fn, payload: clone(p), at: this.host?.clock ?? 0 })
        if (!this.holding.has(fn)) return this.answer(name, p)
        return new Promise((resolve, reject) => {
          this.held.push({ fn, go: () => resolve(this.answer(name, p)), fail: reject })
        })
      }
    }
    return out
  }

  private answer(name: string, p: Payload): unknown {
    const override = this.overrides[name]
    return override ? override(p) : this.own(name, p)
  }

  /** The next `times` reads of keys by name are not answered. */
  failReads(times: number): void {
    this.overrides.entries = (p) => {
      if (p.keys && times-- > 0) throw new HostError('timeout', 'state::entries')
      return this.own('entries', p)
    }
  }

  /** What the fake answers by itself, for an override. */
  own(name: string, p: Payload): unknown {
    switch (name) {
      case 'scopes':
        return {
          scopes: [...this.scopes]
            .filter(([, keys]) => keys.size)
            .map(([scope, keys]) => ({ name: scope, keys: keys.size }))
            .sort((a, b) => byteOrder(a.name, b.name)),
        }
      case 'entries': {
        const all = [...(this.scopes.get(p.scope) ?? [])]
          .filter(([key]) => p.keys || key.startsWith(p.prefix ?? ''))
          .sort((a, b) => byteOrder(a[0], b[0]) * (p.reverse ? -1 : 1))
        const some = p.keys ? all.filter(([key]) => p.keys.includes(key)) : all
        const beyond = (key: string) => byteOrder(key, p.cursor) * (p.reverse ? -1 : 1) > 0
        const rest = p.cursor === undefined ? some : some.filter(([key]) => beyond(key))
        const page = rest.slice(0, p.keys ? this.sent : (p.limit ?? 100))
        return {
          entries: page.map(([key, value]) => {
            const size = this.large.get(`${p.scope}/${key}`)
            return size ? { key, value: null, omitted_bytes: size } : { key, value: clone(value) }
          }),
          ...(page.length < rest.length ? { next_cursor: page[page.length - 1][0] } : {}),
          total: all.length,
          ...this.place(0),
        }
      }
      case 'list_keys':
        return { keys: [...(this.scopes.get(p.scope)?.keys() ?? [])] }
      case 'update': {
        this.before?.()
        this.before = null
        const old = this.get(p.scope, p.key)
        let value: any = clone(old ?? {})
        for (const op of p.ops) {
          if (op.type === 'set' && op.path === '') value = op.value
          else if (op.type === 'set') value[op.path] = op.value
          else if (op.type === 'remove') delete value[op.path]
          else if (op.type === 'merge') {
            let at = value
            for (const step of op.path) at = at[step] ??= {}
            Object.assign(at, op.value)
          } else throw new HostError('invocation_failed', `unknown op ${op.type}`)
        }
        void this.tell(this.change(p.scope, p.key, value, null))
        return { old_value: old ?? null, new_value: clone(value) }
      }
      case 'compare-and-set': {
        const now = this.get(p.scope, p.key)
        // Nothing expected: a stored null is as good as no key, unless it is to create one.
        if (now !== undefined && (p.create || now !== null)) return { swapped: false, current: clone(now) }
        void this.tell(this.change(p.scope, p.key, p.value, null))
        return { swapped: true }
      }
      case 'watchers': {
        if (!this.listeners) throw new HostError('function_not_found', 'state::watchers')
        const watchers = this.listeners[`${p.scope}/${p.key}`] ?? []
        return { watchers: watchers.slice(0, 100), total: watchers.length }
      }
      case 'delete': {
        const old = this.get(p.scope, p.key) ?? null
        void this.tell(this.change(p.scope, p.key, undefined, null))
        return old
      }
      default:
        throw new HostError('function_not_found', name)
    }
  }
}

export const STATUSES = ['paid', 'pending', 'shipped', 'cancelled']

export const order = (i: number): Json => ({
  status: STATUSES[i % 7 < 3 ? 0 : i % 4],
  total: 20 + ((i * 37) % 400) + 0.5,
  gift: i % 8 === 0,
  paid_at: i % 5 === 0 ? null : new Date(NOW - i * MIN).toISOString(),
  customer: { name: `Customer ${i}`, email: `c${i}@example.com` },
  items: Array.from({ length: 1 + (i % 4) }, (_, n) => ({ name: `Item ${n}`, qty: n + 1 })),
})

/** An Acme store: orders that read as a table, flags, a counter, sessions, and the scopes of console runs. */
export function acme(orders = 30): FakeState {
  const fake = new FakeState()
  fake.put('orders', Object.fromEntries(Array.from({ length: orders }, (_, i) => [`${4800 + i}`, order(i)])))
  fake.put('feature-flags', {
    'checkout-v2': { enabled: true, rollout: 25 },
    maintenance: false,
    'new-search': { enabled: false, owner: 'search' },
  })
  fake.put('counters', { 'signups-today': 128 })
  fake.put('sessions', { u_19be: { user: 'ana', expires_at: NOW + 60 * MIN }, note: 'free text', n: 7 })
  for (const id of ['a1b2c3d4e5f6', 'b2c3d4e5f6a7', 'c3d4e5f6a7b8', 'd4e5f6a7b8c9']) {
    fake.put(`console-${id}-batch`, { state: 'done' })
  }
  return fake
}

export interface Started {
  fake: FakeState
  host: TestHost
}

export async function start(
  options: {
    fake?: FakeState
    env?: Partial<Env>
    ui?: TestHostOptions['ui']
    storage?: Record<string, Json>
    page?: string | null
    params?: Json
  } = {},
): Promise<Started & { inst: number }> {
  const fake = options.fake ?? acme()
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'state',
    now: NOW,
    calls: fake.handlers(),
    ui: options.ui,
    env: options.env,
    storage: options.storage,
  })
  fake.host = host
  const inst = options.page === null ? 0 : await host.mount(options.page ?? 'root', options.params)
  // The timers that gather changes (a list, the beat) have run.
  await host.tick(1000)
  return { fake, host, inst }
}

/** The words a person reads, in order. */
export function words(host: TestHost, target?: Parameters<TestHost['findAll']>[0]): string[] {
  const nodes = target === undefined ? host.findAll({}) : host.findAll(target)
  return nodes.flatMap((node) =>
    ['text', 'title', 'subtitle', 'description', 'headline', 'detail', 'label', 'value'].flatMap((name) => {
      const said = node.props?.[name]
      return typeof said === 'string' ? [said] : []
    }),
  )
}

export const WIDE: Partial<Env> = { windowClass: 'wide', width: 1280, height: 800 }

/** The line under a pinned switch's name; undefined when it says nothing. */
export function flagLine(host: TestHost): string | undefined {
  const node = host.findAll('pin-detail')[0]
  return node && node.props?.visible !== false && node.props?.text ? String(node.props.text) : undefined
}
