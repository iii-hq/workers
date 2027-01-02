// What is pushed to a widget, as its script gets it: one read and one observer
// of `widget::data`, by the two functions that a widget reaches.
import { fileURLToPath } from 'node:url'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, beforeAll, expect, test } from 'vitest'
import { build } from './build.mjs'

const CALL = { fn: 'widget::call', input: {}, output: null, state: 'done' } as const
const RUN = {
  at_ms: 1_000,
  data: {
    p95: [212, 208],
    rows: [
      { name: 'cart', ms: 90 },
      { name: 'paid', ms: 140 },
    ],
  },
  state: 'running',
  progress: { done: 2, all: 40 },
}

let bundle: string
let host: TestHost
let message: number
let calls: unknown[]
/** What the broker answers from now on. */
let answer: unknown

beforeAll(async () => {
  bundle = await build(fileURLToPath(new URL('./widgets/fed.tsx', import.meta.url)))
})
afterEach(() => host?.dispose())

async function shown(first: unknown) {
  answer = first
  calls = []
  const broker = (asked: unknown) => {
    calls.push(asked)
    return answer
  }
  host = await createTestHost({ bundle, ns: 'widget', calls: { 'widget::call': broker } })
  message = await host.mountMessage('main', [CALL], { w: 340 })
}
const done = (value: unknown) => ({ outcome: 'done', value })
/** What it draws, without the words that stand for the whole message. */
const lines = () =>
  [...JSON.stringify(host.tree(message)).matchAll(/"text":"([^"]*)"/g)].slice(1).map(([, line]) => line)
const pushed = (value: object) => host.emitObserved('widget::feed', { event: value } as never)

test('before the first push there is nothing, and then all of it', async () => {
  await shown(done(null))
  expect(lines()).toEqual(['p95: none', 'state: none', 'progress: none', 'at: never', 'gone: 0', 'also: none'])
  await pushed(RUN)
  expect(lines()).toEqual([
    'p95: 212 208',
    'state: running',
    'progress: 2/40',
    'at: 1000',
    'gone: 0',
    'cart: 90 of row 1',
    'paid: 140 of row 2',
    'also: 2',
  ])
  expect(host.errors).toEqual([])
})

test('what was pushed before it was opened is read, by one observer for all of it', async () => {
  await shown(done(RUN))
  expect(lines()).toContain('p95: 212 208')
  const observed = [...host.subscriptions.values()]
  expect(observed.map(({ fn, args }) => ({ fn, args }))).toEqual([{ fn: 'widget::feed', args: { fn: 'widget::data' } }])
  // Once as it opens, and once when it is observed: what came in between was no event.
  expect(calls).toEqual(Array(2).fill({ fn: 'widget::data', payload: {} }))
})

test('the last one counts, also when an older one is answered later', async () => {
  let answers: (said: unknown) => void = () => {}
  await shown(new Promise((resolve) => (answers = resolve)))
  await pushed({ ...RUN, state: 'done' })
  answers(done(RUN))
  await host.settle()
  expect(lines()).toContain('state: done')
  // The clock of the engine's machine was set back: what is told now is still the newest.
  await pushed({ ...RUN, at_ms: 500, state: 'failed' })
  expect(lines()).toContain('state: failed')
  // Also of what it reads.
  answer = done({ ...RUN, at_ms: 100, state: 'done' })
  await host.env({ visible: false })
  await host.env({ visible: true })
  expect(lines()).toContain('state: done')
})

test('of two reads the later one counts, whichever is answered first', async () => {
  await shown(done(RUN))
  const answers: ((said: unknown) => void)[] = []
  for (let n = 0; n < 2; n++) {
    answer = new Promise((resolve) => answers.push(resolve))
    await host.env({ visible: false })
    await host.env({ visible: true })
  }
  answers[1](done({ ...RUN, state: 'done' }))
  await host.settle()
  answers[0](done(RUN))
  await host.settle()
  expect(lines()).toContain('state: done')
})

test('a row that is as it was stays, and one that changed is drawn again', async () => {
  await shown(done(RUN))
  const [cart, paid] = RUN.data.rows
  await pushed({ ...RUN, at_ms: 2_000, data: { ...RUN.data, rows: [{ ...cart }, { ...paid, ms: 150 }] } })
  expect(lines()).toContain('cart: 90 of row 1')
  expect(lines()).toContain('paid: 150 of row 3')
  expect(lines()).toContain('gone: 1')
  await pushed({ at_ms: 3_000, line: 'x' })
  expect(lines().slice(0, 3)).toEqual(['p95: none', 'state: none', 'progress: none'])
})

test('a part of it that closes takes nothing from the others', async () => {
  await shown(done(RUN))
  await pushed({ ...RUN, at_ms: 2_000, state: 'done' })
  expect(lines()).not.toContain('also: 2')
  await pushed({ ...RUN, at_ms: 3_000, state: 'done', data: { p95: [1], rows: [] } })
  expect(lines()).toContain('p95: 1')
})

test('back in sight or on the line it is read again, and a refusal leaves what there is', async () => {
  await shown(done(RUN))
  const before = calls.length
  for (const away of [{ visible: false }, { online: false }]) {
    await host.env(away)
    await host.env({ visible: true, online: true })
  }
  expect(calls.length).toBe(before + 2)
  answer = { outcome: 'refused', code: 'archived', message: 'It is archived.' }
  await host.env({ visible: false })
  await host.env({ visible: true })
  expect(lines()).toContain('p95: 212 208')
  await host.tick(60_000)
  expect(calls.length).toBe(before + 3)
  expect(host.errors).toEqual([])
})

test('a widget that read too much as it opened gets it a little later', async () => {
  await shown({ outcome: 'refused', code: 'too_often', message: 'Slower.' })
  expect(lines()).toContain('p95: none')
  answer = done(RUN)
  await host.tick(3_000)
  expect(lines()).toContain('p95: 212 208')
})
