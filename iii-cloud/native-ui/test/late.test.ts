/** A change that iii cloud takes late, whose answer gets lost twice, or that is asked for again while nobody knows. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { HTTP, lasts, SOCKET, WHO } from '../src/model/became'
import { CASES, type Case, later, lossy, plain, WRITE } from './changes'
import { app, called, hold, type Worker, worker } from './fake'
import { hand, mended, withHands } from './hands'
import { giveInside, inside } from './inside'
import { type Json, world } from './world'

let host: TestHost
let page: number
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const LOOKING = 'No answer yet. Looking for up to 3 minutes.'
const start = async (c: Case, w = c.make ? c.make() : plain()()): Promise<Worker> => {
  host = await app(w, {})
  page = await host.mount(...c.page)
  await host.tick(600)
  return w
}
/** Leaves the page, comes back and asks again. */
const askAgain = async (c: Case) => {
  await host.unmount(page)
  page = await host.mount(...c.page)
  await host.tick(100)
  await c.ask(host)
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
/** It can't be asked for again, and its button says why. */
const waits = (tag: string) =>
  host.findAll(tag).map((b) => [b.props?.text, b.props?.enabled]) as unknown as [string, boolean][]

describe.each(Object.entries(CASES))('%s', (_, c) => {
  // Over its socket, and where that breaks at the end once more over HTTP.
  it.each([50, WHO + SOCKET + HTTP])('that is taken after %i s is never said not to have been', async (seconds) => {
    const w = c.make ? c.make() : plain()()
    const take = slow(w)
    await start(c, w)
    await c.ask(host)
    await host.tick(seconds * 1000)
    if (c.alone) expect(waits(c.alone)).toEqual([[LOOKING, false]])
    take()
    await host.tick(61_000)
    expect([said().filter((t) => t.includes('didn’t go through')), w.cloud.writes.length]).toEqual([[], 1])
    expect(said().at(-1)).toBe(later(c, `It went through. ${c.done}`))
  })
  it('whose answer is lost twice is one, and is said to have been done', async () => {
    const w = c.make ? c.make() : plain()()
    const did = lossy(w, 'connection_lost', true, 2)
    await start(c, w)
    await c.ask(host)
    // What is on the screen may have it already: then there is no button for it any more, or one that puts it back.
    if (c.alone) expect(waits(c.alone).filter(([, enabled]) => enabled)).toEqual([])
    else await askAgain(c).catch(() => undefined)
    await host.tick(lasts() + 60_000)
    const same = called(host, WRITE).filter((p) => p.path === did[0].path)
    expect([
      did.filter((p) => p.path === did[0].path).length,
      new Set(same.map((p) => p.idempotency_key)).size,
    ]).toEqual([1, 1])
    expect(said().filter((t) => t.includes('didn’t go through'))).toEqual([])
    expect(said()).toContain(later(c, `It went through. ${c.done}`))
  })
})

describe('what makes one more each time', () => {
  it('waits at every door it has', async () => {
    const of = inside()
    of.applies = 'after_restart:app,live'
    const w = giveInside(worker(world()), of)
    const did = lossy(w, 'timeout', false)
    host = await app(w, {})
    page = await host.mount('values', { id: 'shop-prod' })
    await host.tick(500)
    await host.press('missing-one')
    await host.type('value-field', 'made-up-and-typed')
    await hold(host, 'give')
    await host.tick(300)
    // The first of the two gets no answer: nothing was asked of the other.
    await hold(host, 'restart')
    await host.tick(300)
    expect(waits('restart')).toEqual([[LOOKING, false]])
    await host.unmount(page)
    await host.mount('machine', { id: 'shop-prod', group: 'app' })
    await host.tick(500)
    expect(waits('restart')).toEqual([['Waiting for the answer about restarting app', false]])
    await host.tick(lasts())
    expect(said().at(-1)).toBe('shop production: Couldn’t restart app: it didn’t go through')
    expect(did).toEqual([])
  })
  it('is another one under another name', async () => {
    const c = CASES['a new computer']
    const w = c.make?.() as Worker
    lossy(w, 'timeout', false)
    await start(c, w)
    await c.ask(host)
    await host.tick(300)
    expect(waits('make')).toEqual([[LOOKING, false]])
    await host.type('name', 'leo-box')
    expect(waits('make')).toEqual([['Make leo-box', true]])
  })
})

describe('a second try', () => {
  it('that never left says nothing of the first one', async () => {
    const c = CASES['another size']
    const w = plain()()
    const take = slow(w)
    await start(c, w)
    await c.ask(host)
    await host.tick(31_000)
    w.more[WRITE] = () => {
      throw new HostError('offline', 'You are offline')
    }
    await askAgain(c)
    expect(said().at(-1)).toBe(`${c.not}: You are offline`)
    take()
    await host.tick(61_000)
    expect(said().at(-1)).toBe(later(c, `It went through. ${c.done}`))
  })
  it('of a value may have been another one, and that is said', async () => {
    const w = giveInside(worker(world()), inside())
    const was = w.more['iii-cloud::values::save']
    let asked = 0
    w.more['iii-cloud::values::save'] = (p, h) => {
      asked++
      was(p, h)
      throw new HostError('timeout', 'x')
    }
    host = await app(w, {})
    await host.mount('values', { id: 'shop-prod' })
    await host.tick(500)
    await host.press('missing-one')
    for (const value of ['made-up-one', 'made-up-two']) {
      await host.type('value-field', value)
      await hold(host, 'give')
      await host.tick(500)
    }
    await host.tick(10_000)
    expect(asked).toBe(2)
    expect(said().at(-1)).toMatch(
      /^It went through\. .* It is from one of your tries: give it once more if they weren’t/,
    )
  })
  it('to let an agent into production is looked for as the first one was', async () => {
    // It had it already, and gets it once more: `since` is what tells the two apart.
    const had = hand({ deploys: { made: 1, most: 3 } })
    let row = had
    const w = withHands(worker(mended()), () => [row])
    let given = 0
    w.more['iii-cloud::handoff::reach'] = (p) => {
      if (p.reach === 'production' && p.confirm) {
        const at = new Date(Date.parse(String(had.started_at)) + 60_000).toISOString()
        if (!given++)
          row = { ...had, given: [...(had.given as Json[]), { at, reach: 'production', by: 'x', screen: 'android' }] }
        throw new HostError('timeout', 'x')
      }
      return { handoff_id: p.handoff_id, reach: 'prepare', told: false, confirm: 'w1' }
    }
    host = await app(w, {})
    await host.mount('agent', { id: String(row.id) })
    await host.tick(400)
    await host.press('reach')
    for (let i = 0; i < 2; i++) {
      await hold(host, 'reach:production')
      await host.tick(500)
    }
    await host.tick(lasts() + 60_000)
    expect([given, said().filter((t) => t.includes('didn’t go through'))]).toEqual([2, []])
    expect(said().at(-1)).toBe('courier production: It went through. It may act on production now')
  })
})
