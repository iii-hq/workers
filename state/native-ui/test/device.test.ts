/** What the app keeps on the device, when its storage is slow to answer or does not. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import { acme, type Json, order, start } from './fake'

type Any = Record<string, any>
const PINNED = { pins: [{ scope: 'counters', key: 'signups-today', n: 4 }], last: 4 }
const VIEWS = [{ scope: 'sessions', as: 'list' }]
const menu = (label: string) => (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label === label)

/** An app whose storage holds what it is asked for until `go`, or fails. */
async function opened(ui: Parameters<typeof start>[0], page: string, params: Json) {
  const { host, fake } = await start({ page: null, storage: { pins: PINNED, views: VIEWS }, ...ui })
  const inner = host as TestHost & Any
  const own = inner._request.bind(inner)
  let held: (() => void)[] | null = []
  let failing = false
  inner._request = (id: number, method: number, args: Any) => {
    // A read of the storage is the only request with a key and nothing else.
    if (Object.keys(args).join() !== 'key') return own(id, method, args)
    const answer = () => {
      // The host answers only what it has pending.
      inner.pending.set(id, { method: 'storageGet', args })
      if (failing) inner._error(id, 'unavailable', 'not now')
      else own(id, method, args)
    }
    held ? held.push(answer) : answer()
  }
  await host.mount(page, params)
  await host.tick(1000)
  return {
    host,
    fake,
    go: async (fails = false) => {
      failing = fails
      const mine = held ?? []
      held = fails ? held && [] : null
      for (const answer of mine) answer()
      await host.settle()
      await host.tick(10)
    },
  }
}

it('a key pinned before the storage answered joins the ones it had', async () => {
  const { host, go } = await opened({ ui: { actionMenu: menu('Pin') } }, 'key', { scope: 'orders', key: '4801' })
  await host.press('more')
  await host.press('more')
  // Nothing is written over what is not known yet.
  expect(host.storage.get('pins')).toEqual(PINNED)
  await go()
  expect(host.storage.get('pins')).toEqual({
    pins: [...PINNED.pins, { scope: 'orders', key: '4801', n: 5 }],
    last: 5,
  })
})

it('a view chosen before the storage answered shows at once and stays, beside the others', async () => {
  const { host, go } = await opened({ ui: { actionMenu: menu('Show as a list') } }, 'scope', { scope: 'orders' })
  await host.press('scope-menu')
  expect(host.findAll('keys')).toHaveLength(1)
  expect(host.storage.get('views')).toEqual(VIEWS)
  await go()
  expect(host.findAll('keys')).toHaveLength(1)
  expect(host.storage.get('views')).toEqual([...VIEWS, { scope: 'orders', as: 'list' }])
})

it('views chosen before the storage answered keep what it had of them, also past the most it keeps', async () => {
  // The one changed longest ago of as many as are kept.
  const views = [
    { scope: 'orders', as: 'table', hidden: ['total'] },
    ...Array.from({ length: 99 }, (_, i) => ({ scope: `s${i}`, as: 'list' })),
  ]
  const fake = acme().put('carts', { a: order(1), b: order(2) })
  const { host, go } = await opened({ fake, ui: { actionMenu: menu('Show as a list') }, storage: { views } }, 'scope', {
    scope: 'carts',
  })
  await host.mount('scope', { scope: 'orders' })
  for (const { id } of host.findAll('scope-menu')) await host.press(id)
  await go()
  const kept = host.storage.get('views') as Any[]
  expect(kept).toHaveLength(100)
  expect(kept.slice(-2)).toEqual([
    { scope: 'carts', as: 'list' },
    { scope: 'orders', as: 'list', hidden: ['total'] },
  ])
})

it('a storage that fails is not an empty one: nothing is written, and it is read again', async () => {
  const { host, go } = await opened({ ui: { actionMenu: menu('Pin') } }, 'key', { scope: 'orders', key: '4801' })
  await go(true)
  await host.press('more')
  await go(true)
  expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
  expect(host.storage.get('pins')).toEqual(PINNED)
  // Read again by itself.
  await go()
  await host.tick(20_000)
  await host.press('more')
  await host.tick(500)
  expect((host.storage.get('pins') as Any).pins.map((pin: Any) => pin.key)).toEqual(['signups-today', '4801'])
})
