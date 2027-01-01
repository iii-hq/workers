// The SDK of a widget as its script uses it: `iii` with one way out, and the
// component in each place where the app draws it.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, beforeAll, expect, test } from 'vitest'
import * as widget from '../src/index'
import { build } from './build.mjs'

type Answer = Record<string, unknown>

let bundle: string
let host: TestHost
/** What the broker answers, by function. */
let answers: Record<string, Answer | Promise<Answer>>
let calls: unknown[]
/** The message of `shown`. */
let message: number

const widgetOf = (name: string) => fileURLToPath(new URL(`./widgets/${name}.tsx`, import.meta.url))

beforeAll(async () => {
  bundle = await build(widgetOf('orders'), 'Orders', 'What was ordered')
})
afterEach(() => host?.dispose())

/** What the app mounts a widget with, in a conversation. */
const CALL = { fn: 'widget::call', input: {}, output: null, state: 'done' } as const

/** In a conversation, `w` wide, where the app is as `env` says. */
async function shown(w = 340, script = bundle, env: object = {}, first: Answer | Promise<Answer> = orders(12)) {
  answers = { 'orders::count': first, 'orders::own': orders(1) }
  calls = []
  const broker = (asked: unknown) => {
    const { fn } = asked as { fn: string }
    calls.push(asked)
    return answers[fn] ?? { outcome: 'refused', code: 'not_listed', message: 'It is not in its list.' }
  }
  host = await createTestHost({ bundle: script, ns: 'widget', calls: { 'widget::call': broker } })
  await host.env(env)
  message = await host.mountMessage('main', [CALL], { w })
}

/** The line of the widget that starts with `about: `; in its message, unless said. */
const text = (about: string, inst = message) => {
  const lines = JSON.stringify(host.tree(inst)).matchAll(/"text":"([^"]*)"/g)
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

test('a read that comes too soon keeps what is shown, and is made again by itself when it may be', async () => {
  await shown()
  const soon = (retry_ms: number) => ({ outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms })
  answers['orders::count'] = soon(40_000)
  await press('Read again')
  expect(text('orders')).toContain('12')
  const before = calls.length
  await host.tick(39_000)
  expect(calls.length).toBe(before)
  // Still too soon, by a little.
  answers['orders::count'] = soon(500)
  await host.tick(1_000)
  expect(calls.length).toBe(before + 1)
  expect(text('orders')).toContain('12')
  answers['orders::count'] = { outcome: 'done', value: { count: 14 } }
  await host.tick(500)
  expect(text('orders')).toContain('14')
  await host.tick(120_000)
  expect(calls.length).toBe(before + 2)
  expect(host.errors).toEqual([])
})

test('a read that was made meanwhile is not made once more', async () => {
  await shown()
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Read again')
  answers['orders::count'] = { outcome: 'done', value: { count: 14 } }
  // A touch isn't held back.
  await press('Read again')
  expect(text('orders')).toContain('14')
  const before = calls.length
  await host.tick(20_000)
  expect(calls.length).toBe(before)
})

test('a read that comes too soon is not made again for a part that is gone', async () => {
  const soon = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  const closes = await build(widgetOf('closes'))
  for (const when of ['its answer is here', 'it is on its way']) {
    await shown(340, closes)
    const end = later()
    await press('Read again')
    if (when === 'its answer is here') await end(soon)
    await press('Close')
    await end(soon)
    const before = calls.length
    await host.tick(20_000)
    expect(calls.length, when).toBe(before)
    expect(host.errors).toEqual([])
    host.dispose()
  }
})

test('the answer to something else never stands for one that comes too soon', async () => {
  await shown()
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Tuesday')
  expect(text('orders')).toContain('failed: too_soon')
  await host.tick(9_000)
  expect(text('orders')).toContain('failed: too_soon')
  answers['orders::count'] = { outcome: 'done', value: { count: 3 } }
  await host.tick(9_000)
  expect(text('orders')).toContain('3')
  expect(calls.at(-1)).toEqual({ fn: 'orders::count', payload: { day: 'tuesday' } })
  expect(host.errors).toEqual([])
})

const orders = (count: number) => ({ outcome: 'done', value: { count } })
const placed = (count: number) => host.emitObserved('widget::feed', { event: { count } } as never)
/** The next read is on its way until what this gives back is called. */
function later() {
  let end = (_: Answer) => {}
  answers['orders::count'] = new Promise<Answer>((resolve) => {
    end = resolve
  })
  return async (answer: Answer) => {
    end(answer)
    await host.tick(1)
  }
}

test('what an event brings is newer than a read that was asked before it', async () => {
  await shown()
  for (const old of [orders(12), { outcome: 'failed', code: 'shop_shut', message: 'Come back.' }]) {
    const end = later()
    await press('Read again')
    await placed(20)
    expect(text('orders')).toContain('20')
    await end(old)
    expect(text('orders')).toContain('20')
  }
  answers['orders::count'] = orders(21)
  await press('Read again')
  expect(text('orders')).toContain('21')
  expect(host.errors).toEqual([])
})

test('what an event brings takes the place of a read that failed, until the next one', async () => {
  await shown()
  answers['orders::count'] = { outcome: 'failed', code: 'shop_shut', message: 'Come back.' }
  await press('Read again')
  expect(text('orders')).toContain('failed: shop_shut')
  await placed(20)
  expect(text('orders')).toContain('20')
  await press('Read again')
  expect(text('orders')).toContain('failed: shop_shut')
})

test('what an event brought stays while the next read comes too soon', async () => {
  await shown()
  await placed(20)
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Read again')
  expect(text('orders')).toContain('20')
  answers['orders::count'] = orders(21)
  await host.tick(9_000)
  expect(text('orders')).toContain('21')
})

test('of two reads on their way, the one that was asked last stays, whichever ends first', async () => {
  await shown()
  const first = later()
  await press('Tuesday')
  const second = later()
  await press('Read again')
  await second(orders(4))
  await first(orders(3))
  expect(text('orders')).toContain('4')
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Read again')
  expect(text('orders')).toContain('4')
  expect(host.errors).toEqual([])
})

const AWAY = [{ visible: false }, { online: false }]
const BACK = { visible: true, online: true }
/** How often `fn` was called. */
const asked = (fn = 'orders::count') => calls.filter((call) => (call as { fn: string }).fn === fn).length

/** The widget `comes`, with what it read first. */
async function comes(env: object = BACK) {
  await shown(340, await build(widgetOf('comes')), env)
  expect([text('orders'), text('loads')]).toEqual(['orders: 12', 'loads: 1'])
  expect(asked()).toBe(1)
}

test.each(AWAY)('what it read is read again as it is back from %o, and stands until then', async (away) => {
  await comes()
  await host.env(away)
  expect(asked()).toBe(1)
  const end = later()
  await host.env(BACK)
  expect(calls.filter((call) => (call as { fn: string }).fn === 'orders::count')).toEqual([
    { fn: 'orders::count', payload: {} },
    { fn: 'orders::count', payload: {} },
  ])
  // Nobody asked for it: it doesn't say that it loads.
  expect([text('orders'), text('loads')]).toEqual(['orders: 12', 'loads: 1'])
  await end(orders(14))
  expect([text('orders'), text('loads')]).toEqual(['orders: 14', 'loads: 1'])
  await host.tick(60_000)
  expect(asked()).toBe(2)
  expect(host.errors).toEqual([])
})

test('away in two ways, it is back once', async () => {
  await comes()
  await host.env({ visible: false })
  await host.env({ online: false })
  await host.env({ visible: true })
  expect(asked()).toBe(1)
  await host.env({ online: true, theme: 'light' })
  expect(asked()).toBe(2)
  await host.env({ width: 900 })
  expect(asked()).toBe(2)
})

test.each(AWAY)('drawn while it is away (%o) it reads, and again as it is back', async (away) => {
  await comes(away)
  await host.env(BACK)
  expect(asked()).toBe(2)
})

test('what isn’t to be read now isn’t, back or not, and is read once', async () => {
  await comes()
  await press('Turn')
  await host.env({ visible: false })
  await host.env(BACK)
  expect(asked()).toBe(1)
  await press('Turn')
  expect(asked()).toBe(2)
  // One that looks at `visible` by itself reads once too.
  expect(asked('orders::own')).toBe(2)
})

test('back, what an event brings is newer than the read', async () => {
  await comes()
  await host.env({ online: false })
  const end = later()
  await host.env(BACK)
  await placed(20)
  expect(text('orders')).toBe('orders: 20')
  await end(orders(14))
  expect([text('orders'), text('loads')]).toEqual(['orders: 20', 'loads: 1'])
})

test('back too soon, what it shows stands until it may read', async () => {
  await comes()
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await host.env({ visible: false })
  await host.env(BACK)
  expect([text('orders'), text('loads')]).toEqual(['orders: 12', 'loads: 1'])
  const end = later()
  await host.tick(9_000)
  expect(asked()).toBe(3)
  await end(orders(14))
  expect([text('orders'), text('loads')]).toEqual(['orders: 14', 'loads: 1'])
})

test('too soon, a read that was asked for says that it loads as it is made again', async () => {
  await comes()
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Read again')
  expect([text('orders'), text('loads'), text('loading')]).toEqual(['orders: 12', 'loads: 2', 'loading: no'])
  await host.tick(9_000)
  expect([text('orders'), text('loads')]).toEqual(['orders: 12', 'loads: 3'])
})

test('a read of its return that fails leaves what is shown, and says so', async () => {
  await comes()
  const failed: Answer = { outcome: 'failed', code: 'shop_shut', message: 'Come back.' }
  answers['orders::count'] = failed
  await host.env({ online: false })
  await host.env(BACK)
  expect([text('orders'), text('fails'), text('loads')]).toEqual(['orders: 12', 'fails: shop_shut', 'loads: 1'])
  // One that was asked for is as it was: only the failure is there.
  await press('Read again')
  expect([text('orders'), text('fails')]).toEqual(['orders: reading', 'fails: shop_shut'])
  // Nothing is shown now, and nothing of before comes back with another that fails, or comes too soon.
  answers['orders::count'] = { outcome: 'failed', code: 'shop_gone', message: 'Gone.' }
  await host.env({ online: false })
  await host.env(BACK)
  expect([text('orders'), text('fails')]).toEqual(['orders: reading', 'fails: shop_gone'])
  answers['orders::count'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await host.env({ online: false })
  await host.env(BACK)
  expect([text('orders'), text('fails')]).toEqual(['orders: reading', 'fails: shop_gone'])
  answers['orders::count'] = orders(14)
  await host.tick(9_000)
  expect([text('orders'), text('fails'), text('loads')]).toEqual(['orders: 14', 'fails: no', 'loads: 2'])
  expect(host.errors).toEqual([])
})

test('a read that somebody asked for says that it loads, whoever else reads', async () => {
  await comes()
  // Asked before it was back, and after.
  for (const before of [true, false]) {
    const loads = Number(text('loads').split(' ')[1])
    await host.env({ visible: false })
    const end = later()
    if (before) await press('Read again')
    await host.env(BACK)
    if (!before) await press('Read again')
    expect([text('loads'), text('loading')]).toEqual([`loads: ${loads + 1}`, 'loading: yes'])
    await end(orders(14))
    expect([text('orders'), text('loads')]).toEqual(['orders: 14', `loads: ${loads + 1}`])
  }
})

test('with nothing to show yet, or a failure, it is read again as well', async () => {
  const script = await build(widgetOf('comes'))
  for (const [first, says] of [
    [new Promise<Answer>(() => {}), 'no'],
    [{ outcome: 'failed', code: 'shop_shut', message: 'Come back.' }, 'shop_shut'],
  ] as const) {
    await shown(340, script, BACK, first)
    const before = [text('orders'), text('fails'), text('loading')]
    expect(before).toEqual(['orders: reading', `fails: ${says}`, `loading: ${says === 'no' ? 'yes' : 'no'}`])
    await host.env({ online: false })
    const end = later()
    await host.env(BACK)
    expect([text('orders'), text('fails'), text('loading')]).toEqual(before)
    await end(orders(14))
    expect([text('orders'), text('loads')]).toEqual(['orders: 14', 'loads: 1'])
    expect(host.errors).toEqual([])
    host.dispose()
  }
})

test('a call from a handler says how long to wait', async () => {
  await shown()
  answers['orders::cancel'] = { outcome: 'refused', code: 'too_soon', message: 'Later.', retry_ms: 9_000 }
  await press('Cancel')
  expect(text('said')).toContain('IiiError too_soon: Later. 9000')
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

test('in a conversation it is a message: its words, and how wide it is', async () => {
  await shown()
  expect(host.ready?.messages).toEqual([
    { id: 'main', of: ['widget::call'], when: 'done', catalog: 10, reads: ['widget::call'] },
  ])
  expect(host.messageShows(message)).toEqual({ shows: 'view', text: 'What was ordered', left: [] })
  expect(text('place')).toMatch(/message.*340/)
  await host.resizeMessage(message, 612)
  expect(text('place')).toMatch(/message.*612/)
})

test('it knows its place elsewhere too', async () => {
  await shown()
  const context = await host.mount('root', { place: 'context', width: 310 })
  expect(text('place', context)).toMatch(/context.*310/)
  const page = await host.mount('root', { place: 'somewhere else' })
  expect(text('place', page)).toMatch(/page.*\d/)
  await host.mountWidget('main', {}, { size: 'L', w: 358, h: 300 })
  expect(host.errors).toEqual([])
})

test('one that fails as it draws is stopped, and not left as its words', async () => {
  host = await createTestHost({ bundle: await build(widgetOf('broken')), ns: 'widget', strict: false })
  await expect(host.mountMessage('main', [CALL])).rejects.toThrow('no orders in the answer')
  expect(host.errors).toMatchObject([{ fatal: true }])
})

test('one that fails at a touch says so, and stays', async () => {
  host = await createTestHost({ bundle: await build(widgetOf('slips')), ns: 'widget', strict: false })
  const inst = await host.mountMessage('main', [CALL])
  await press('Slip')
  expect(host.errors).toMatchObject([{ message: 'slipped' }])
  expect(host.errors[0]?.fatal).toBeUndefined()
  expect(host.messageShows(inst).shows).toBe('view')
})

test('what a widget doesn’t have is not in its SDK', () => {
  // The names stay in this module's types; `build.mjs` takes them out of the
  // script, whose names are these.
  const sdk = JSON.parse(readFileSync(new URL('../dist/sdk.json', import.meta.url), 'utf8'))
  const given = new Set<string>([...Object.keys(sdk.components), ...sdk.values])
  for (const name of ['Page', 'Sheet', 'Video', 'defineApp', 'Mosaic']) expect(name in sdk.left_out, name).toBe(true)
  for (const name of Object.keys(sdk.left_out)) expect(given.has(name), name).toBe(false)
  for (const name of given) expect(name in widget, name).toBe(true)
})
