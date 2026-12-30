// The SDK of a widget as its script uses it: `iii` with one way out, and the
// component in each place where the app draws it.
import { fileURLToPath } from 'node:url'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, beforeAll, expect, test } from 'vitest'
import * as widget from '../src/index'
import { LEFT_OUT } from '../src/left-out.mjs'
import { build } from './build.mjs'

type Answer = Record<string, unknown>

let bundle: string
let host: TestHost
/** What the broker answers, by function. */
let answers: Record<string, Answer>
let calls: unknown[]

beforeAll(async () => {
  bundle = await build(fileURLToPath(new URL('./widgets/orders.tsx', import.meta.url)), 'Orders')
})
afterEach(() => host?.dispose())

async function shown(params: Record<string, unknown> = {}) {
  answers = { 'orders::count': { outcome: 'done', value: { count: 12 } } }
  calls = []
  const broker = (asked: unknown) => {
    const { fn } = asked as { fn: string }
    calls.push(asked)
    return answers[fn] ?? { outcome: 'refused', code: 'not_listed', message: 'It is not in its list.' }
  }
  host = await createTestHost({ bundle, ns: 'widget', calls: { 'widget::call': broker } })
  await host.mount('root', params as never)
}

/** The line of the widget that starts with `about: `. */
const text = (about: string) => {
  const lines = JSON.stringify(host.tree()).matchAll(/"text":"([^"]*)"/g)
  return [...lines].map(([, line]) => line).find((line) => line?.startsWith(`${about}: `)) ?? ''
}
const press = (button: string) => host.press({ type: 'Button', text: button })

test('a call is a call of the broker, and its answer is the function’s own', async () => {
  await shown()
  expect(calls).toEqual([{ fn: 'orders::count', payload: { day: 'monday' } }])
  expect(text('orders')).toContain('12')
  answers['orders::cancel'] = { outcome: 'done' }
  await press('Cancel')
  expect(calls.at(-1)).toEqual({ fn: 'orders::cancel', payload: {} })
  expect(text('said')).toContain('answered null')
})

test.each([
  ['refused', { outcome: 'refused', code: 'needs_a_tap', message: 'Touch it.' }, 'IiiError needs_a_tap: Touch it.'],
  ['failed', { outcome: 'failed', code: 'shop_shut', message: 'Come back.' }, 'IiiError shop_shut: Come back.'],
  // The app answers `asks` by itself; a host that doesn't leaves a call that failed.
  ['asks', { outcome: 'asks', ask_id: 'oa_1' }, 'IiiError failed: The call did not run.'],
  ['nothing', {}, 'IiiError failed: The call did not run.'],
])('%s is an error with a code', async (_, answer, said) => {
  await shown()
  answers['orders::cancel'] = answer
  await press('Cancel')
  expect(text('said')).toContain(said)
  expect(host.errors).toEqual([])
})

test('a read that fails is no end of the widget, and is made again when what it asks changes', async () => {
  await shown()
  answers['orders::count'] = { outcome: 'refused', code: 'too_often', message: 'Slower.' }
  await press('Tuesday')
  expect(calls.at(-1)).toEqual({ fn: 'orders::count', payload: { day: 'tuesday' } })
  expect(text('orders')).toContain('failed: too_often')
  answers['orders::count'] = { outcome: 'done', value: { count: 3 } }
  await press('Read again')
  expect(text('orders')).toContain('3')
  expect(host.errors).toEqual([])
})

test('it observes the feed, and gets the event out of it', async () => {
  await shown()
  const source = { args: { fn: 'orders::on-placed', args: { shop: 'acme' }, filters: { status: 'placed' } } }
  expect([...host.subscriptions.values()]).toMatchObject([{ fn: 'widget::feed', ...source }])
  await host.emitObserved('widget::feed', { event: { count: 13 } } as never)
  expect(text('event')).toContain('13')
  await host.emitObserved('widget::feed', {} as never)
  expect(text('event')).toContain('nothing')
})

test('it knows its place and how wide it is', async () => {
  await shown({ place: 'context', width: 310 })
  expect(text('place')).toMatch(/context.*310/)
  host.dispose()
  await shown({ place: 'somewhere else' })
  expect(text('place')).toMatch(/message.*\d/)
  await host.mountWidget('main', {}, { size: 'L', w: 358, h: 300 })
  expect(host.errors).toEqual([])
})

test('what a widget doesn’t have is not in its SDK', async () => {
  // The names stay in this module's types; `build.mjs` takes them out of the
  // script, whose names are these.
  const { default: sdk } = await import('../dist/sdk.json', { with: { type: 'json' } })
  const given = new Set([...Object.keys(sdk.components), ...sdk.values])
  for (const name of Object.keys(LEFT_OUT)) expect(given.has(name), name).toBe(false)
  for (const name of given) expect(name in widget, name).toBe(true)
})
