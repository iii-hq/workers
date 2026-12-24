/** What each page asks while it stays open, with something on its way at every place that can have it. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { computer, farm, giveComputers } from './computers'
import { app, called, DESK, read, worker } from './fake'
import { hand, withHands } from './hands'
import { giveInside, inside } from './inside'
import { domain } from './settings'
import { aFile } from './stores'
import { type Json, MINUTE, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())

/** What is told as it is written, line by line: the log of a version being built, and what an agent does. */
const LIVE = /\/logs$|^iii-cloud::agent::feed$/
const PAGES: [string, Json][] = [
  ['root', {}],
  ['needs', {}],
  ['week', {}],
  ['day', {}],
  ['agents', {}],
  ['versions', {}],
  ['activity', {}],
  ['computers', {}],
  ['computer-new', { team: 'team-acme' }],
  ['env', { id: 'shop-prod' }],
  ['env', { id: 'cour-prod', tab: 'deploys' }],
  ['logs', { id: 'cour-prod' }],
  ['values', { id: 'shop-prod' }],
  ['config', { id: 'cour-prod' }],
  ['machines', { id: 'cour-prod' }],
  ['machine', { id: 'cour-prod', group: 'live' }],
  ['speed', { id: 'cour-prod' }],
  ['data', { id: 'cour-prod' }],
  ['store', { id: 'cour-prod', store: 'store-main' }],
  ['settings', { id: 'cour-prod' }],
  ['deploy', { env: 'shop-prod', id: 'dep-shop-prod-214' }],
  ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
  ['back', { env: 'cour-prod' }],
  ['up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }],
  ['new', {}],
  ['agent', { id: String(hand().id) }],
  ['code', { env: 'cour-prod' }],
]
/** Every slow thing at once: a configuration, an address, a store, a file of one and a computer. */
function moving() {
  const of = inside()
  for (const v of of.config['cour-prod'].versions.slice(-1)) v.status = 'pending'
  of.set.domains['cour-prod'] = [domain('a.example', 'verifying')]
  of.stored = { ...of.stored, files: { 'store-main': aFile('queued', {}) } }
  for (const s of of.stores['cour-prod'].slice(1)) s.status = 'provisioning'
  const w = giveInside(worker(world(), { without: new Set() }), of)
  return withHands(giveComputers(w, farm({ computers: [computer('studio', { state: 'starting' })] })), () => [hand()])
}

describe('a page that stays open', () => {
  it.each(
    PAGES,
  )('asks for each thing three times a minute at most, and for little in all: %s %o', async (page, params) => {
    host = await app(moving(), { env: DESK })
    await host.mount(page, params as never)
    await host.tick(MINUTE)
    const before = host.requests.length
    await host.tick(5 * MINUTE)
    const by = new Map<string, number>()
    for (const r of host.requests.slice(before)) {
      if (r.method !== 'call') continue
      const { path, query, environment_id } = (r.args.payload ?? {}) as Json
      const what = path ? `${path}` : String(r.args.fn ?? r.args.functionId)
      const key = LIVE.test(what) ? what : `${what} ${JSON.stringify(query ?? environment_id ?? '')}`
      by.set(key, (by.get(key) ?? 0) + 1 / 5)
    }
    const slow = [...by].filter(([k]) => !LIVE.test(k))
    expect(slow.filter(([, n]) => n > 3.2)).toEqual([])
    expect(slow.reduce((sum, [, n]) => sum + n, 0)).toBeLessThan(20)
    expect([...by].filter(([, n]) => n > 12.2)).toEqual([])
  })
  it('has no env file of this machine opened for a page: nobody asked for one', async () => {
    host = await app(moving(), { env: DESK })
    for (const page of ['values', 'versions', 'day']) {
      const at = await host.mount(page, { id: 'shop-prod' } as never)
      await host.tick(6 * MINUTE)
      await host.unmount(at)
    }
    const asked = called(host, 'iii-cloud::values')
    expect(asked.length).toBeGreaterThan(1)
    expect(asked.filter((p) => p.unasked !== true)).toEqual([])
  })
  it('never asks a worker for what it says it doesn’t have', async () => {
    const w = moving()
    w.without.add('iii-cloud::values')
    host = await app(w, { env: DESK })
    for (const [page, params] of PAGES) {
      const at = await host.mount(page, params as never)
      await host.tick(1000)
      await host.unmount(at)
    }
    await host.mount('values', { id: 'shop-prod' })
    await host.tick(1000)
    expect([called(host, 'iii-cloud::values'), read(host).join(' ')]).toEqual([
      [],
      expect.stringContaining('too old for it'),
    ])
  })
})
