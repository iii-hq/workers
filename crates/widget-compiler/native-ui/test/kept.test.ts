// What the person set, kept on the device by the host's storage.
import { fileURLToPath } from 'node:url'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, beforeAll, expect, test } from 'vitest'
import { build } from './build.mjs'

const CALL = { fn: 'widget::call', input: {}, output: null, state: 'done' } as const

let bundle: string
let breaks: string
let host: TestHost
let message: number
let calls: number

beforeAll(async () => {
  const widget = (name: string) => build(fileURLToPath(new URL(`./widgets/${name}.tsx`, import.meta.url)))
  bundle = await widget('keeps')
  breaks = await widget('breaks')
})
afterEach(() => host?.dispose())

/** What the host does with a request in the place of what it does by itself. */
interface Inside {
  pending: Map<number, object>
  _request(req: number, method: number, args: { key?: string }): void
  _respond(req: number, ok: boolean, value: unknown): void
  _error(req: number, code: string, message: string): void
}
type Instead = (inside: Inside, req: number, method: number, key?: string) => boolean
/** Of the catalogue's requests. */
const [GET, SET] = [40, 41]

async function shown(storage: Record<string, unknown> = {}, instead: Instead = () => false, script = bundle) {
  calls = 0
  const broker = () => {
    calls++
    return {}
  }
  host = await createTestHost({
    bundle: script,
    ns: 'widget',
    calls: { 'widget::call': broker },
    storage: storage as never,
  })
  const inside = host as unknown as Inside
  const serve = inside._request.bind(host)
  inside._request = (req, method, args) => {
    inside.pending.set(req, { method, args })
    if (!instead(inside, req, method, args.key)) serve(req, method, args)
  }
  message = await host.mountMessage('main', [CALL], { w: 340 })
}
const text = (about: string) => {
  const lines = [...JSON.stringify(host.tree(message)).matchAll(/"text":"([^"]*)"/g)].map(([, line]) => line)
  return lines.find((line) => line.startsWith(`${about}: `))?.slice(about.length + 2)
}
const press = (button: string) => host.press({ type: 'Button', text: button })

test('what was set is there again, and nothing of it is a call', async () => {
  await shown()
  expect(text('off')).toBe('15')
  expect([...host.storage]).toEqual([])
  await press('25')
  expect([...host.storage]).toEqual([['off', 25]])
  const kept = Object.fromEntries(host.storage)
  expect(calls).toBe(0)
  host.dispose()
  await shown(kept)
  expect(text('off')).toBe('25')
})

test('two parts of a widget that keep the same have the same, also after one was closed', async () => {
  await shown()
  await press('More')
  expect([text('off'), text('again')]).toEqual(['25', '25'])
  await press('Close')
  await press('25')
  await press('Close')
  await press('More')
  expect([text('off'), text('again')]).toEqual(['35', '35'])
  expect(host.storage.get('off')).toBe(35)
})

test('what sets it by the last one is not made again by what it set', async () => {
  await shown()
  await press('Tell')
  expect(text('off')).toBe('16')
  await press('25')
  expect(text('off')).toBe('25')
  await press('Tell')
  expect(text('off')).toBe('26')
  expect(host.errors).toEqual([])
})

test.each([
  ['a text where the number was', { off: '25' }, 'off', '15'],
  ['a list where the number was', { off: [25] }, 'off', '15'],
  ['nothing', { off: null }, 'off', '15'],
  ['one that may not be any more', { lamp: 'floor' }, 'lamp', 'desk'],
  ['one that may', { lamp: 'wall' }, 'lamp', 'wall'],
  ['one that makes the question throw', { throws: '{' }, 'throws', 'a'],
  [
    'an item without one of its names',
    { list: [{ name: 'b', on: false }, { name: 'c' }] },
    'list',
    '[{name:a,on:true}]',
  ],
  ['an item of another shape', { list: [{ name: 'b', on: 1 }] }, 'list', '[{name:a,on:true}]'],
  ['items with more than they had', { list: [{ name: 'b', on: false, x: 1 }] }, 'list', '[{name:b,on:false,x:1}]'],
  ['no items', { list: [] }, 'list', '[]'],
  ['any, where the first one says no shape', { any: 'x' }, 'any', 'x'],
  ['a list, where the first one was empty', { empty: [1, 2] }, 'empty', '2'],
  ['no list, where the first one was empty', { empty: { length: 2 } }, 'empty', '0'],
])('kept is %s', async (_, storage, about, expected) => {
  await shown(storage)
  expect(text(about)).toBe(expected)
  expect(host.errors).toEqual([])
})

test('what the person set while it was being read stays', async () => {
  let reading = 0
  await shown({}, (_, req, method, key) => {
    if (method !== GET || key !== 'off') return false
    reading = req
    return true
  })
  await press('25')
  expect(reading).toBeGreaterThan(0)
  const inside = host as unknown as Inside
  inside._respond(reading, true, { value: 40 })
  await host.settle()
  expect(text('off')).toBe('25')
})

test('an app that keeps nothing leaves it a signal, and what is too much is told to who wrote it', async () => {
  for (const code of ['forbidden', 'quota']) {
    await shown({}, (inside, req, method) => {
      if (method !== GET && method !== SET) return false
      inside._error(req, code, 'No.')
      return true
    })
    await press('25')
    await host.settle()
    expect(text('off'), code).toBe('25')
    const told = host.errors.map(({ message, fatal }) => ({ message, fatal }))
    const over = { message: expect.stringContaining('more than is kept'), fatal: undefined }
    expect(told, code).toEqual(code === 'quota' ? [over] : [])
    host.dispose()
  }
})

test('what is of its shape and breaks the drawing is an error that the host hears', async () => {
  await shown({ lamp: 'wall' }, undefined, breaks)
  expect(text('price')).toBe('60')
  host.dispose()
  await expect(shown({ lamp: 'floor' }, undefined, breaks)).rejects.toThrow("cannot read property 'usd'")
  // It is started again with nothing kept.
  host.dispose()
  await shown({}, undefined, breaks)
  expect(text('price')).toBe('45')
})
