/** The app over a world, in the test host. */
import { limits } from '@iii-dev/native-ui/catalog.json'
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { madeUp, refusal } from './schemas'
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
  'canvas::agents',
  'canvas::hand',
  'canvas::agreed::read',
  'canvas::pictures',
]

/** What was said between the app and the worker that the worker's schemas don't have: `calm` fails with it. */
const odd: string[] = []

/** Functions that answer nothing of their own accord: `let(fn)` lets the oldest call through. */
export class Held {
  private waiting = new Map<string, { say: () => void; fail: () => void }[]>()
  constructor(readonly fns: string[]) {}
  pass(fn: string, said: unknown): unknown {
    if (!this.fns.includes(fn)) return said
    return new Promise((resolve, reject) => {
      const one = { say: () => resolve(said), fail: () => reject(new HostError('timeout', 'no answer')) }
      this.waiting.set(fn, [...(this.waiting.get(fn) ?? []), one])
    })
  }
  async let(host: TestHost, fn: string): Promise<void> {
    this.waiting.get(fn)?.shift()?.say()
    await host.settle()
  }
  /** The newest one, before those that were asked earlier. */
  async letLast(host: TestHost, fn: string): Promise<void> {
    this.waiting.get(fn)?.pop()?.say()
    await host.settle()
  }
  async fail(host: TestHost, fn: string): Promise<void> {
    this.waiting.get(fn)?.shift()?.fail()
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
        const no = refusal(fn, payload ?? {})
        if (no) odd.push(`the worker refuses this call: ${no}`)
        const broken = w.broken[fn]
        if (broken) throw new HostError(broken.code, broken.message)
        try {
          // As it was when it was asked, whatever happens on its way.
          const said = JSON.parse(JSON.stringify(answer(w, fn, (payload ?? {}) as Json, host.clock)))
          const never = madeUp(fn, said)
          if (never) odd.push(`the worker never answers this: ${never}`)
          if (w.lost.delete(fn)) throw new HostError('timeout', 'no answer')
          return hold ? hold.pass(fn, said) : said
        } catch (e) {
          if (e instanceof Refused) throw new HostError(e.code, e.message)
          if (!(e instanceof HostError)) odd.push(`the worker in memory broke: ${e}`)
          throw e
        }
      },
    ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'canvas',
    now: NOW,
    // The phone's, on every machine: by the clock of clock.ts there is no slow one to make up for.
    stepBudgetMs: limits.stepBudgetMs,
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
export const DESKTOP = { windowClass: 'wide', width: 1368, height: 900, platform: 'macos' } as const

/** The worker's event, once what it brings is read and drawn. */
export async function changed(host: TestHost, id: string, what = 'boards'): Promise<void> {
  const never = madeUp('canvas::on-change', { canvas_id: id, what })
  if (never) odd.push(`the worker never says this: ${never}`)
  await host.emitObserved('canvas::on-change', { canvas_id: id, what } as never)
  await host.tick(300)
}

const payloads = (host: TestHost, fn: string): Json[] =>
  host.requests.filter((r) => r.method === 'call' && r.args.fn === fn).map((r) => (r.args.payload ?? {}) as Json)

/** The payloads `fn` was called with, without the keys that tell one call from another. */
export const called = (host: TestHost, fn: string): Json[] =>
  payloads(host, fn).map(({ request_id: _, ...payload }) => payload)

/** Those keys. */
export const keys = (host: TestHost, fn: string): unknown[] => payloads(host, fn).map((p) => p.request_id)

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
  const all = { exceptions, violations, errors, odd: odd.splice(0) }
  if (Object.values(all).some((some) => some.length)) throw new Error(JSON.stringify(all, null, 2))
}
