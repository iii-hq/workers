/** The iii-cloud worker of the tests: what it answers from a made-up iii cloud (world.ts), and nothing real behind it. */

import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { answer, type Json, NOW, status, type World } from './world'

export interface Worker {
  cloud: World
  status: Json
  /** Another answer of a function, or of a new one; a throw is its refusal. Read at each call. */
  more: Record<string, (payload: Json, host: TestHost) => unknown>
  /** Functions this worker is too old to have. */
  without: Set<string>
  /** The answer is lost, once: the change happened. */
  lost: Set<string>
}

export const worker = (cloud: World, more: Partial<Worker> = {}): Worker => ({
  cloud,
  status: status(),
  more: {},
  without: new Set(['iii-cloud::logs::said', 'iii-cloud::clone', 'iii-cloud::handoffs']),
  lost: new Set(),
  ...more,
})

const PHONE = { windowClass: 'compact', width: 390, height: 844, timeZone: 'America/Sao_Paulo' } as const
export const FOLD = { windowClass: 'wide', width: 851, height: 900 } as const
export const DESK = { windowClass: 'wide', width: 1440, height: 900 } as const

export async function app(w: Worker, { env, ...options }: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const answers: Record<string, (payload: Json, host: TestHost) => unknown> = {
    'iii-cloud::status': () => w.status,
    'iii-cloud::api': (p) => {
      if (p.method !== 'GET') throw new HostError('PERSON_ONLY', 'iii-cloud::api only reads')
      return answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as Json)
    },
    'iii-cloud::api::write': (p) => answer(w.cloud, String(p.method), String(p.path), {}, p.idempotency_key, p.body),
    'iii-cloud::handoffs': () => ({ handoffs: [] }),
    'iii-cloud::handoff': () => ({
      id: 'hand-1',
      marker: '[iii-cloud hand-off hand1]',
      delivered: false,
      session_id: null,
    }),
    'iii-cloud::logs::said': () => ({ read: 0, capped: false, groups: [] }),
    'iii-cloud::clone': (p) => {
      if (!p.repository) throw new HostError('invalid', 'missing field `repository`')
      return { path: `/home/ana/work/${String(p.repository).split('/').pop()}` }
    },
    'iii-cloud::connect': () => ({}),
    'iii-cloud::stream::follow': (p) => ({ follow_id: p.follow_id }),
    'iii-cloud::stream::unfollow': () => ({}),
  }
  for (const fn of Object.keys(w.more)) answers[fn] ??= () => ({})
  const calls = Object.fromEntries(
    Object.entries(answers)
      .filter(([fn]) => !w.without.has(fn))
      .map(([fn, say]) => [
        fn,
        (payload: unknown, host: TestHost) => {
          const said = (w.more[fn] ?? say)(payload as Json, host)
          if (w.lost.delete(fn)) throw new HostError('timeout', 'The engine didn’t answer in time')
          return said instanceof Promise ? said : JSON.parse(JSON.stringify(said))
        },
      ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'iii-cloud',
    now: NOW,
    ...options,
    env: { ...PHONE, ...env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'badge']) {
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
/** The paths read of iii cloud. */
export const paths = (host: TestHost): string[] => called(host, 'iii-cloud::api').map((p) => String(p.path))
/** The tags on screen that begin so, in order, without that beginning. */
export function tagged(host: TestHost, prefix: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['tree']>) => {
    if (!node || node.props?.visible === false) return
    const tag = node.props?.testTag
    if (typeof tag === 'string' && tag.startsWith(prefix)) out.push(tag.slice(prefix.length))
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(host.tree())
  return out
}
