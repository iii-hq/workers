/** A long day: what an agent does in an hour, each act another, with the longest texts the worker tells. A step over 250 ms on a phone ends the app. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import { act, DESK, MAC, NOW, SANDBOX, TASK } from './data'
import { acme, acts, app } from './fake'

/** The longest step here, in ms: a phone is several times slower, and ends an app at 250. */
const STEP = 60
/** CI's own machines are slower than that (ci.yml says how much). */
const SCALE = Number(process.env.III_NATIVE_UI_BUDGET_SCALE ?? 1)
/** As long as the worker lets a text of that kind be (src/presence.rs, src/journal.rs). */
const text = (most: number) =>
  'the quantity counted at the gate before anybody opened the boxes '.repeat(20).slice(0, most)
const talk = (i: number) => ({ id: `${text(190)}${i % 9}`, name: `${text(190)}${i % 9}` })
const RUN = { run: 'run-1', app: `${text(80)}…`, stage: 'ended', started_ms: NOW - 9e5, ended_ms: NOW }
const LONGEST = {
  ...TASK,
  ...RUN,
  app_name: RUN.app,
  goal: `${text(600)}…`,
  reason: `${text(400)}…`,
  asks: `${text(120)}…`,
  status: 'needs_text',
  input_keys: Array.from({ length: 40 }, (_, i) => `${i} ${text(116)}…`),
}
const many = Array.from({ length: 300 }, (_, i) => {
  const at = NOW - i * 11_000
  if (i % 3 === 0)
    return act(SANDBOX, at, {
      action: 'click',
      x: (i * 37) % 1280,
      y: (i * 53) % 800,
      changed: i % 2 === 0,
      conversation: talk(i),
    })
  if (i % 3 === 1)
    return act(MAC, at, {
      action: 'invoke',
      target: { role: 'button', name: `${text(117)}${i}` },
      app: RUN.app,
      run: 'run-1',
      conversation: talk(i),
    })
  return act(SANDBOX, at, {
    action: 'press',
    keys: ['ctrl', String.fromCharCode(97 + (i % 26))],
    changed: false,
    conversation: talk(i),
  })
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
/** As many again, and more, on the worker: they are asked for as somebody goes through them. */
const BEHIND = Array.from({ length: 4700 }, (_, i) => {
  const at = NOW - (300 + i) * 11_000
  return act(i % 2 ? SANDBOX : MAC, at, { action: 'click', x: i % 1280, y: i % 800, conversation: talk(i) })
})
it.each([
  ['did', {}, {}],
  ['did', {}, WIDE],
])('with 5,000 of them, every step of %s fits too (%o, %o)', async (name, params, options) => {
  let longest = Infinity
  for (let i = 0; i < 8 && (i < 2 || longest >= STEP * SCALE); i++) {
    const world = acme({ acts: [...many, ...BEHIND] })
    const host = await app(world, options)
    const took = watched(host)
    await host.mount(name, params)
    await host.tick(10)
    for (let page = 0; page < 6; page++) {
      if ('env' in options) await host.press('older')
      else await host.emit('rows', 'endReached')
      await host.tick(10)
    }
    for (let page = 0; page < 3; page++) {
      await host.press('newer')
      await host.tick(10)
    }
    await acts(host, world, act(SANDBOX, NOW + 1000, { action: 'click', x: 5, y: 5 }))
    await host.tick(1000)
    longest = Math.min(longest, took())
    const { exceptions, violations } = host
    host.dispose()
    expect([exceptions, violations]).toEqual([[], []])
  }
  if (process.env.III_TIMES)
    process.stderr.write(`5,000 behind, ${name}${'env' in options ? ' wide' : ''}: ${longest.toFixed(0)} ms\n`)
  expect(longest).toBeLessThan(STEP * SCALE)
})

it.each([
  ['root', {}, {}],
  ['live', { session: 'c2' }, {}],
  ['did', {}, {}],
  ['wheel', { session: 'c2' }, {}],
  ['now', {}, {}],
  ['task', { session: 'c1' }, {}],
  ['root', {}, WIDE],
  ['did', {}, WIDE],
])('300 different acts fit in a step of %s (%o, %o)', async (name, params, options) => {
  // The best of a few, until it fits: what else the machine does is not the script's time.
  let [shown, next] = [Infinity, Infinity]
  const fits = () => Math.max(shown, next) < STEP * SCALE
  for (let i = 0; i < 8 && (i < 2 || !fits()); i++) {
    const stage = name === 'task' ? 'asking' : 'ended'
    const world = acme({
      acts: many,
      sessions: [{ ...MAC, run: { ...RUN, stage } }, SANDBOX, DESK],
      tasks: { c1: { ...LONGEST, stage, answerable: true } },
    })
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
  expect(shown).toBeLessThan(STEP * SCALE)
  expect(next).toBeLessThan(STEP * SCALE)
})
