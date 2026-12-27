/**
 * What a page with thirty projects does at one go: the iii app stops a script that holds it for 250 ms, and its page is
 * gone. A slow phone, or a busy one, is several times slower than this machine, so each step has to be a small part of
 * that. It is counted in the script's own time, and against a loop of the same script: neither who else uses the
 * machine nor how fast it is counts.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, FOLD, PHONE, worker } from './fake'
import { at, crowd, deployment, type Json, type World } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
/** What the tests of the SDK don't tell: the parts of a host that hold a script to its time. */
interface Inner {
  ctx: { evalCode: (code: string) => { value?: { dispose: () => void } } }
  _budget: (ms: number, where: string, run: () => unknown) => unknown
}
const cpu = (run: () => void): number => {
  const from = process.cpuUsage()
  run()
  const { user, system } = process.cpuUsage(from)
  return (user + system) / 1000
}
const LOOP = '{ let n = 0; for (let i = 0; i < 40000; i++) n += [i, n % 7].length }'
/** Kept from the start, more of it each time: the script's memory is tidied at other steps, and none counts that every time. */
const ballast = (n: number) => `globalThis.ballast = Array.from({ length: ${n * 9000} }, () => ({}))`
const TIMES = 4

/** The longest step of a page from its opening until it stands still, in loops: each step as it was in the best of a few openings. */
async function longest(page: string, env: Json): Promise<number> {
  const openings: number[][] = []
  let loop = Number.POSITIVE_INFINITY
  for (let n = 0; n < TIMES; n++) {
    if (n) host.dispose()
    host = await app(worker(busy()), { env, stepBudgetMs: 5000 } as never)
    const inner = host as unknown as Inner
    const own = inner._budget.bind(host)
    const run = (code: string) => inner.ctx.evalCode(code).value?.dispose()
    for (let i = 0; i < 5; i++)
      loop = Math.min(
        loop,
        cpu(() => run(LOOP)),
      )
    run(ballast(n))
    const steps: number[] = []
    inner._budget = (ms, where, step) => {
      let out: unknown
      steps.push(cpu(() => (out = own(ms, where, step))))
      return out
    }
    await host.mount(page, {})
    await host.tick(2000)
    openings.push(steps)
  }
  expect(new Set(openings.map((o) => o.length)).size).toBe(1)
  const best = openings[0].map((_, i) => Math.min(...openings.map((o) => o[i])))
  return Math.max(...best) / loop
}
/** Four of each environment in the week, no two of which took as long. */
function busy(): World {
  const w = crowd()
  Object.entries(w.deployments).forEach(([env, all], i) => {
    if (!/^p\d/.test(env)) return
    for (let k = 1; k < 4; k++)
      all.push(
        deployment({
          n: 4 - k,
          env,
          asked: at(-3 - k, i % 24, (i * 7) % 60),
          took: 30 + i * 3 + k * 40,
          by: 'Leo',
          sha: `abc123${k}`,
          message: 'More of it',
        }),
      )
  })
  return w
}

describe('no step is long with thirty projects', () => {
  // A loop is 7 ms of a fast machine. The week once took 6.4 of them at one go on a phone and 10.7 on a desk, and the
  // app stopped it on a busy one.
  const MOST = 2.7
  it.each([
    ['the week on a phone', 'week', PHONE],
    ['the week on a desk', 'week', DESK],
    ['the day on a phone', 'day', PHONE],
    ['the first page on a phone', 'root', PHONE],
    ['the first page on a foldable', 'root', FOLD],
    ['the first page on a desk', 'root', DESK],
  ] as const)(
    'of %s',
    async (_, page, env) => {
      expect(await longest(page, env)).toBeLessThan(MOST)
    },
    60_000,
  )
})
