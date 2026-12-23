/** The app over a world, in the test host. */
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { answer, type Json, NOW, part, Refused, SAO_PAULO, type World } from './world'

const CALLS = [
  'canvas::list',
  'canvas::get',
  'canvas::find',
  'canvas::update',
  'canvas::delete',
  'canvas::export',
  'canvas::rounds::list',
  'canvas::rounds::get',
  'canvas::rounds::bring-back',
  'canvas::notes::add',
  'canvas::notes::edit',
  'canvas::notes::remove',
  'canvas::notes::send',
]

/** Functions that answer nothing of their own accord: `let(fn)` lets the oldest call through. */
export class Held {
  private waiting = new Map<string, (() => void)[]>()
  constructor(readonly fns: string[]) {}
  pass(fn: string, said: unknown): unknown {
    if (!this.fns.includes(fn)) return said
    return new Promise((resolve) => {
      this.waiting.set(fn, [...(this.waiting.get(fn) ?? []), () => resolve(said)])
    })
  }
  async let(host: TestHost, fn: string): Promise<void> {
    this.waiting.get(fn)?.shift()?.()
    await host.settle()
  }
}

/** On a phone, 390 dp wide, at 14:32 on Friday 18 December 2026, in São Paulo. */
export async function app(
  w: World,
  { hold, ...options }: Partial<TestHostOptions> & { hold?: Held } = {},
): Promise<TestHost> {
  const calls = Object.fromEntries(
    CALLS.map((fn) => [
      fn,
      (payload: unknown, host: TestHost) => {
        const broken = w.broken[fn]
        if (broken) throw new HostError(broken.code, broken.message)
        try {
          // As it was when it was asked, whatever happens on its way.
          const said = JSON.parse(JSON.stringify(answer(w, fn, (payload ?? {}) as Json, host.clock)))
          if (w.lost.delete(fn)) throw new HostError('timeout', 'no answer')
          return hold ? hold.pass(fn, said) : said
        } catch (e) {
          throw e instanceof Refused ? new HostError(e.code, e.message) : e
        }
      },
    ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'canvas',
    now: NOW,
    ...options,
    env: { timeZone: SAO_PAULO, width: 390, height: 844, ...options.env },
    calls: {
      ...calls,
      'canvas::file': (payload: unknown) => part(w, payload as Json),
      ...options.calls,
    } as TestHostOptions['calls'],
  })
}

export const PHONE = { windowClass: 'compact', width: 390, height: 844 } as const
export const FOLD = { windowClass: 'wide', width: 779, height: 882 } as const
export const DESKTOP = { windowClass: 'wide', width: 1368, height: 900 } as const

/** The worker's event, once what it brings is read and drawn. */
export async function changed(host: TestHost, id: string, what = 'boards'): Promise<void> {
  await host.emitObserved('canvas::on-change', { canvas_id: id, what } as never)
  await host.tick(300)
}

/** The payloads `fn` was called with. */
export const called = (host: TestHost, fn: string): Json[] =>
  host.requests.filter((r) => r.method === 'call' && r.args.fn === fn).map((r) => (r.args.payload ?? {}) as Json)

/** Every text on the page that is on top, in order. */
export const words = (host: TestHost): string[] =>
  host.findAll({}).flatMap(({ props }) => {
    if (!props || props.visible === false) return []
    return ['title', 'subtitle', 'text', 'headline', 'detail', 'description', 'placeholder', 'error']
      .map((name) => props[name])
      .filter((v): v is string => typeof v === 'string' && v !== '')
  })

/** Nothing went wrong that nobody looked for. */
export function calm(host: TestHost): void {
  const { exceptions, violations, errors } = host
  if (exceptions.length || violations.length || errors.length)
    throw new Error(JSON.stringify({ exceptions, violations, errors }, null, 2))
}
