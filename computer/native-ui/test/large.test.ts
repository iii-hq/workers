/** A long day: what an agent does in an hour, each act another, with long names. A step over 250 ms on a phone ends the app. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import { act, MAC, NOW, SANDBOX } from './data'
import { acme, acts, app } from './fake'

/** A phone is about this much slower than the machine a test runs on, and the budget of a step is 250 ms there. */
const PHONE = 6
/** CI's own machines are slower than that (ci.yml says how much). */
const SCALE = Number(process.env.III_NATIVE_UI_BUDGET_SCALE ?? 1)
const long = 'the quantity counted at the gate before anybody opened the boxes '.repeat(3)
const many = Array.from({ length: 300 }, (_, i) => {
  const at = NOW - i * 11_000
  if (i % 3 === 0)
    return act(SANDBOX, at, { action: 'click', x: (i * 37) % 1280, y: (i * 53) % 800, changed: i % 2 === 0 })
  if (i % 3 === 1) return act(MAC, at, { action: 'invoke', target: { role: 'button', name: `${long}${i}` } })
  return act(SANDBOX, at, { action: 'press', keys: ['ctrl', String.fromCharCode(97 + (i % 26))], changed: false })
})

/** The longest step so far, in ms: what the host spends in the script in one go. */
function watched(host: TestHost): () => number {
  const inner = host as unknown as { _budget: (ms: number, where: string, fn: () => unknown) => unknown }
  const run = inner._budget.bind(inner)
  let longest = 0
  inner._budget = (ms, where, fn) => {
    const from = performance.now()
    try {
      return run(ms, where, fn)
    } finally {
      longest = Math.max(longest, performance.now() - from)
    }
  }
  return () => {
    const was = longest
    longest = 0
    return was
  }
}

const WIDE = { env: { width: 1440, height: 900, windowClass: 'wide' as const } }
it.each([
  ['root', {}, {}],
  ['live', { session: 'c2' }, {}],
  ['did', {}, {}],
  ['wheel', { session: 'c2' }, {}],
  ['now', {}, {}],
  ['root', {}, WIDE],
  ['did', {}, WIDE],
])('300 different acts fit in a step of %s (%o, %o)', async (name, params, options) => {
  // The best of a few, until it fits: what else the machine does is not the script's time.
  let [shown, next] = [Infinity, Infinity]
  const fits = () => Math.max(shown, next) * PHONE < 250 * SCALE
  for (let i = 0; i < 8 && (i < 2 || !fits()); i++) {
    const world = acme({ acts: many })
    const host = await app(world, options)
    const longest = watched(host)
    await host.mount(name, params)
    await host.tick(10)
    shown = Math.min(shown, longest())
    await acts(host, world, act(SANDBOX, NOW + 1000, { action: 'click', x: 5, y: 5 }))
    await host.tick(1000)
    next = Math.min(next, longest())
    const { exceptions, violations } = host
    host.dispose()
    expect([exceptions, violations]).toEqual([[], []])
  }
  if (process.env.III_TIMES)
    process.stderr.write(
      `${name}${'env' in options ? ' wide' : ''}: ${shown.toFixed(0)} ms, an act more ${next.toFixed(0)} ms\n`,
    )
  expect(shown * PHONE).toBeLessThan(250 * SCALE)
  expect(next * PHONE).toBeLessThan(250 * SCALE)
})
