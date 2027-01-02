// The guide's examples, which agents start from: each draws what it promises
// with what its functions answer, when they don't, and when a person touches it.
import { fileURLToPath } from 'node:url'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, expect, test } from 'vitest'
import { build } from './build.mjs'

let host: TestHost
let calls: number
let message: number
/** What a function that the person doesn't allow is refused with. */
const SAID_NO = { outcome: 'refused', code: 'said_no', message: 'The person said no.' }
/** What the app mounts a widget with, in a conversation. */
const CALL = { fn: 'widget::call', input: {}, output: null, state: 'done' } as const
afterEach(() => host?.dispose())

async function shown(name: string, answers: Record<string, unknown>) {
  const bundle = await build(fileURLToPath(new URL(`../examples/${name}.tsx`, import.meta.url)))
  calls = 0
  const broker = (asked: unknown) => {
    const { fn } = asked as { fn: string }
    calls++
    if (answers[fn] === SAID_NO) return SAID_NO
    return fn in answers
      ? { outcome: 'done', value: answers[fn] }
      : { outcome: 'refused', code: 'not_allowed', message: 'Not in this conversation.' }
  }
  host = await createTestHost({ bundle, ns: 'widget', calls: { 'widget::call': broker } })
  message = await host.mountMessage('main', [CALL], { w: 340 })
}

const drawn = () => JSON.stringify(host.tree(message))

test('photos: reads, observes, pauses and goes on', async () => {
  const answers: Record<string, unknown> = { 'photos::progress': { moved: 1240, total: 4900, paused: false } }
  await shown('photos', answers)
  expect(drawn()).toContain('1,240')
  await host.emitObserved('widget::feed', { event: { moved: 1250, total: 4900, paused: false } } as never)
  expect(drawn()).toContain('1,250')
  answers['photos::pause'] = { moved: 1250, total: 4900, paused: true }
  await host.press({ type: 'Button', text: 'Pause' })
  expect(drawn()).toContain('Nothing moves until you go on')
  // Its conversation doesn't let it go on: a notice, and the widget stays.
  await host.press({ type: 'Button', text: 'Go on' })
  expect(host.toasts).toMatchObject([{ text: 'Not in this conversation.' }])
  expect(drawn()).toContain('1,250')
  expect(host.errors).toEqual([])
})

test('photos: nobody is told of their own no', async () => {
  await shown('photos', {
    'photos::progress': { moved: 1240, total: 4900, paused: false },
    'photos::pause': SAID_NO,
  })
  await host.press({ type: 'Button', text: 'Pause' })
  expect(calls).toBe(2)
  expect(host.toasts).toEqual([])
  expect(drawn()).not.toContain('Nothing moves')
})

test('photos and orders say so when nothing answers', async () => {
  for (const name of ['photos', 'orders']) {
    await shown(name, {})
    expect(drawn(), name).toMatch(/The move doesn’t answer|Not in this conversation/)
    expect(host.errors).toEqual([])
    host.dispose()
  }
})

test('seats: works by itself, and calls nothing', async () => {
  await shown('seats', {})
  const before = drawn()
  await host.slide({ type: 'Slider' }, [60])
  expect(drawn()).not.toBe(before)
  expect(calls).toBe(0)
})

test('sale: a page of three blocks, and one number in its card', async () => {
  const answer = {
    sold: 1946,
    hoped: 2400,
    days: [
      { name: 'Thu', sold: 280 },
      { name: 'Fri', sold: 392 },
      { name: 'Sat', sold: 371 },
    ],
    steps: [
      { name: 'Cart', people: 3910 },
      { name: 'Address', people: 3480 },
      { name: 'Paid', people: 1946 },
    ],
  }
  await shown('sale', { 'shop::sale': answer })
  expect(drawn()).toContain('1,946')
  expect(drawn()).not.toContain('sold 392')
  const page = await host.mount('root', { place: 'page' })
  const all = () => JSON.stringify(host.tree(page))
  for (const tag of ['sold', 'days', 'steps']) expect(all(), tag).toContain(`"testTag":"${tag}"`)
  expect(all()).toContain('454')
  expect(all()).toContain('Fri sold 392')
  // 1,534 of the 3,480 who got to it didn't pay.
  expect(all()).toContain('Most leave at “Address”')
  await host.select({ type: 'Chart', labels: ['Thu', 'Fri', 'Sat'] }, 0)
  expect(all()).toContain('Thu sold 280')
  await host.emitObserved('widget::feed', { event: { ...answer, sold: 1950 } } as never)
  expect(all()).toContain('1,950')
  expect(host.errors).toEqual([])
})

test('sale: a shop that is new has no best day, and no step where people leave', async () => {
  const none = { sold: 0, hoped: 2400, days: [], steps: [] }
  const went = (...people: number[]) => ['Cart', 'Address', 'Paid'].map((name, at) => ({ name, people: people[at] }))
  for (const [answer, day, step] of [
    [none, 'No day yet', 'Nobody left on the way yet'],
    [{ ...none, days: [{ name: 'Thu', sold: 0 }], steps: went(0, 0, 0) }, 'Thu sold 0', 'Nobody left on the way yet'],
    [{ ...none, steps: went(10, 0, 0) }, 'No day yet', 'Most leave at “Cart”'],
  ] as const) {
    await shown('sale', { 'shop::sale': answer })
    const page = await host.mount('root', { place: 'page' })
    const all = JSON.stringify(host.tree(page))
    expect(all).toContain(day)
    expect(all).toContain(step)
    expect(all).not.toMatch(/undefined|Infinity|NaN|“”/)
    expect(host.errors).toEqual([])
    host.dispose()
  }
})

/** What was pushed to it, as the broker says it. */
const pushed = (data: unknown, at_ms = 1_000) => ({ at_ms, data, state: 'running', progress: { done: 1, all: 40 } })

test('progress: nothing yet, then what the script of the work pushed', async () => {
  const answers: Record<string, unknown> = { 'widget::data': null }
  await shown('progress', answers)
  expect(drawn()).toContain('The first round isn’t over yet')
  // A round that took none is a round.
  await host.emitObserved('widget::feed', { event: pushed({ p95: [0] }) } as never)
  expect(drawn()).toContain('"0 ms"')
  await host.emitObserved('widget::feed', { event: pushed({ p95: [231, 208] }) } as never)
  expect(drawn()).toMatch(/208.*231/)
  expect(host.errors).toEqual([])
})

test('decisions: what the agent pushed, and a row more', async () => {
  const first = { what: 'One page', why: 'Two lost a fifth of the people' }
  await shown('decisions', { 'widget::data': pushed({ decided: [first], open: ['Who pays for returns'] }) })
  expect(drawn()).toContain('Two lost a fifth of the people')
  expect(drawn()).toContain('Who pays for returns')
  const more = { what: 'Returns are free', why: 'It is what people ask first' }
  await host.emitObserved('widget::feed', { event: pushed({ decided: [first, more], open: [] }, 2_000) } as never)
  expect(drawn()).toMatch(/One page.*Returns are free/)
  expect(drawn()).not.toContain('Still open')
  expect(host.errors).toEqual([])
})

test('discount: what the person set is said in words, and is there again', async () => {
  await shown('discount', {})
  await host.slide({ type: 'Slider' }, [25])
  expect(drawn()).toMatch(/\$6\.75.*25.*sells at .*\$33\.75/)
  await host.select({ type: 'Segmented' }, 2)
  expect(Object.fromEntries(host.storage)).toEqual({ off: 25, lamp: 'Floor' })
  expect(calls).toBe(0)
  expect(host.errors).toEqual([])
})
