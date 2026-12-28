/** Whatever makes a new version of an environment has one name: while one of them has no answer none of the others is sent. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { backKey, sendKey, versionKey } from '../src/actions'
import { WRITE } from './changes'
import { app, hold, type Worker, worker } from './fake'
import { inside } from './inside'
import { giveUp, rising } from './up'
import { type Json, MINUTE } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const button = (tag: string) => [host.prop(tag, 'text'), host.prop(tag, 'enabled'), host.prop(tag, 'loading')]
const versions = (w: Worker) =>
  w.cloud.deployments['shop-prod'].slice(0, 2).map((d: Json) => [d.number, d.type ?? null])

/** shop, all of one branch, with what production needs, and a setting that waits for the next deploy. */
const shop = () => {
  const w = worker(rising())
  for (const p of w.cloud.projects) if (p.name === 'shop') for (const e of p.envs) e.branch = 'main'
  const of = inside()
  for (const name of ['CARD_SIGNING_KEY', 'GIFT_CARD_SIGNING_KEY'])
    of.values['shop-prod'][name] = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
  of.set.settings['shop-prod'] = { pending: ['healthcheck'] } as never
  return giveUp(w, of) as Worker
}
/** The first one is taken when `take` is called, and its answer never comes. */
const slow = (w: Worker) => {
  const was = w.more[WRITE]
  let first: (() => unknown) | null = null
  w.more[WRITE] = (p, h) => {
    if (first) return was(p, h)
    first = () => was(p, h)
    return new Promise(() => undefined)
  }
  return () => first?.()
}
const open = async (page: string, params: Json) => {
  const id = await host.mount(page, params as never)
  await host.tick(600)
  return id
}
const UP = { project: 'shop', from: 'shop-stg', to: 'shop-prod' }

describe('a version of shop production nobody knows the end of', () => {
  it.each([
    ['Deploy now', 'settings', { id: 'shop-prod' }, 'deploy-now', /^sending #\d+’s commit again$/],
    ['a way back', 'back', { env: 'shop-prod' }, 'hold-back', /^going back to #\d+$/],
  ])('keeps a newer commit from being sent up: %s', async (_, page, params, tag, about) => {
    const w = shop()
    const take = slow(w)
    host = await app(w, {})
    const first = await open(page, params)
    await hold(host, tag)
    // From the moment it was sent, and not only once its answer is late.
    await host.tick(1000)
    await host.unmount(first)
    const next = await open('up', UP)
    expect(button('send-up').slice(1)).toEqual([false, true])
    await host.tick(31_000)
    const [text, enabled] = button('send-up')
    expect([String(text).replace(/^Waiting for the answer about /, ''), enabled]).toEqual([
      expect.stringMatching(about),
      false,
    ])
    expect(host.prop('send-up', 'a11yLabel')).toBe(text)
    take()
    await host.tick(61_000)
    expect(versions(w)).toEqual([
      [215, page === 'back' ? 'rollback' : expect.anything()],
      [214, expect.anything()],
    ])
    expect(said().at(-1)).toMatch(/It went through\./)
    await host.unmount(next)
  })
  it('keeps a way back from being asked for on top of a commit that was sent up', async () => {
    const w = shop()
    slow(w)
    host = await app(w, {})
    const first = await open('up', UP)
    await hold(host, 'send-up')
    await host.tick(31_000)
    await host.unmount(first)
    for (const [page, params, tag] of [
      ['back', { env: 'shop-prod' }, 'hold-back'],
      ['settings', { id: 'shop-prod' }, 'deploy-now'],
      ['env', { id: 'shop-prod' }, 'back:shop-prod'],
    ] as const) {
      const id = await open(page, params)
      expect(button(tag).slice(0, 2), page).toEqual([
        'Waiting for the answer about sending b27e0d4 to shop production',
        false,
      ])
      await host.unmount(id)
    }
    // Once it is sure that it wasn’t, each is free again.
    await host.tick(3 * MINUTE)
    await open('back', { env: 'shop-prod' })
    expect(button('hold-back')[1]).not.toBe(false)
  })
  it('leaves other environments alone', async () => {
    const w = shop()
    slow(w)
    host = await app(w, {})
    const first = await open('back', { env: 'shop-prod' })
    await hold(host, 'hold-back')
    await host.tick(31_000)
    await host.unmount(first)
    await open('back', { env: 'cour-prod' })
    expect(button('hold-back')[1]).not.toBe(false)
  })
})

describe('the names of them', () => {
  it('are one for the environment, and one for each door', () => {
    const e = { id: 'shop-prod' } as never
    expect(new Set([versionKey(e), backKey(e), sendKey(e)]).size).toBe(3)
  })
})
