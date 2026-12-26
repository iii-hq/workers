/** What each page asks while it stays open, with something on its way at every place that can have it. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { computer, farm, giveComputers } from './computers'
import { app, called, DESK, read, worker } from './fake'
import { hand, withHands } from './hands'
import { giveInside, inside } from './inside'
import { LOGS } from './logs'
import { domain } from './settings'
import { aFile } from './stores'
import { type Json, MINUTE, NOW, world } from './world'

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
  const w = giveInside(worker(world(), { without: new Set(), more: { ...LOGS } }), of)
  return withHands(giveComputers(w, farm({ computers: [computer('studio', { state: 'starting' })] })), () => [hand()])
}

/** What the worker opens an env file for: one that is 1Password's asks the person each time. */
const OPENS = ['values', 'logs::said', 'version::changes', 'handoff::changes'].map((f) => `iii-cloud::${f}`)
const pressed = () => OPENS.flatMap((fn) => called(host, fn).filter((p) => p.unasked !== true))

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
    // Only who opens the log asked for it, and once: what is read again nobody asked for.
    expect(pressed()).toHaveLength(page === 'logs' ? 1 : 0)
  })
  it('says of each such reading that nobody asked for it, and of the ones on Home', async () => {
    host = await app(moving(), { env: DESK })
    for (const [page, params] of PAGES.filter(([p]) => ['env', 'values', 'deploy', 'back', 'agent'].includes(p))) {
      const at = await host.mount(page, params as never)
      await host.tick(2 * MINUTE)
      await host.unmount(at)
    }
    // What an agent changed is read where there is something: `agent.test.ts` has it.
    expect(OPENS.filter((fn) => !called(host, fn).length)).toEqual(OPENS.slice(-1))
    const before = called(host, OPENS[1]).length
    await host.mountWidget('repeats', {}, { size: 'M', w: 352, h: 118 })
    await host.tick(30 * MINUTE)
    expect(called(host, OPENS[1]).length).toBeGreaterThan(before + 1)
    expect(pressed()).toEqual([])
  })
  it('reads no log again for what is new: a deploy tells every stage, and a log is up to 40,000 lines', async () => {
    const said = () => called(host, OPENS[1])
    /** Every reading of lines, by whichever way. */
    const logs = () =>
      said().length + called(host, 'iii-cloud::api').filter((p) => /\/logs(\/\w+)?$/.test(String(p.path))).length
    const news = async (minutes: number) => {
      for (let i = 0; i < minutes * 30; i++) {
        await host.emitObserved('iii-cloud::on-change', { kind: 'deploy' })
        await host.tick(2000)
      }
    }
    const [from, to] = [NOW - 60 * MINUTE, NOW - 45 * MINUTE]
    const agent = { id: String(hand().id) }
    for (const [page, params, minute] of [
      ['logs', { id: 'cour-prod' }, 1],
      ['logs', { id: 'cour-prod', from, to }, 1],
      ['env', { id: 'cour-prod' }, 1],
      ['agent', agent, 1],
    ] as const) {
      host = await app(moving(), { env: DESK })
      await host.mount(page, params)
      await host.tick(2500)
      const [had, read] = [said().length, logs()]
      expect([page, had]).toEqual([page, expect.any(Number)])
      await news(3)
      expect([page, said().length - had <= 3 * minute]).toEqual([page, true])
      // On a desk the hours and the voices are counted by themselves, a few times a minute.
      expect([page, logs() - read <= 3 * 12]).toEqual([page, true])
      host.dispose()
    }
    host = await app(moving())
    await host.mountWidget('repeats', {}, { size: 'M', w: 352, h: 118 })
    await host.tick(2500)
    await news(3)
    expect(said().length).toBeLessThanOrEqual(2)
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
