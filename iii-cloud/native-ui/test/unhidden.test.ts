/** The words of a log where a value of a secret may stand among them: each page that draws them by itself says so. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, PHONE, read, tagged, type Worker, worker } from './fake'
import { BEGAN, hand, mended, withHands } from './hands'
import { answerLines, answerSaid, LOGS, show } from './logs'
import { iso, type Json, MINUTE, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())

const SAID = 'iii-cloud::logs::said'
const WHY = "`.env` wasn't opened, so a value kept there may be shown here."
const SAYS = `.env wasn't opened, so a value kept there may be shown here. Open the log to hide it.`
const [SHOWN, HIDDEN] = ['the bank refused copper-lantern', 'the bank refused [redacted]']

/** The worker forgets it as it starts again. */
let opened = false
/** A project whose `.env` is a pipe of 1Password's: opened once somebody asks, and hidden for all from then on. */
function piped(w: Worker, why: string = WHY): Worker {
  opened = false
  w.without.delete(SAID)
  Object.assign(w.more, LOGS, {
    [SAID]: (p: Json) => {
      opened ||= p.unasked !== true
      const said = { text: opened ? HIDDEN : SHOWN, at: iso(BEGAN) }
      return {
        ...answerSaid(p),
        read: 215,
        whole: { problems: true, others: true },
        groups: [
          { id: 'bank', say: said.text, worker: 'api', level: 'error', count: 4, state: 'new', holes: [] },
          { id: 'route', say: 'GET /parcels 503', worker: 'api', level: 'error', count: 9, state: 'same', holes: [] },
        ].map((g) => ({
          ...g,
          source: 'worker',
          first: iso(BEGAN),
          last: iso(BEGAN),
          sample: g.id === 'bank' ? said : { ...said, text: g.say },
          buckets: [0, 1, 3],
        })),
        unhidden: opened ? null : why,
      }
    },
    'iii-cloud::logs::lines': (p: Json) => answerLines(p),
  })
  return w
}
const row = () => hand()
const text = () => `${read(host).join(' ')} ${host.findAll('said').length ? JSON.stringify(host.items('said')) : ''}`
const pressed = () => called(host, SAID).filter((p) => p.unasked !== true).length

describe('a pipe that nobody asked to open', () => {
  it('is told of on the environment’s page, and opened with the log', async () => {
    for (const env of [PHONE, FOLD, DESK]) {
      host = await app(piped(worker(world())), { env })
      await host.mount('env', { id: 'cour-prod' })
      await host.tick(1500)
      expect(read(host, 'log')).toEqual(expect.arrayContaining([SAYS, SHOWN]))
      expect([read(host, 'unhidden'), pressed()]).toEqual([[SAYS], 0])
      await host.press('open-log')
      await host.tick(1500)
      expect([host.deck.at(-1)?.name, pressed()]).toEqual(['logs', 1])
      await host.back()
      await host.tick(1500)
      expect(read(host, 'log')).toContain(HIDDEN)
      expect([tagged(host, 'unhidden'), text().includes(SHOWN), pressed()]).toEqual([[], false, 1])
      if (env !== DESK) host.dispose()
    }
  })
  it('is opened with the log also where that log was read a moment ago, or opens on its lines', async () => {
    for (const lined of [false, true]) {
      host = await app(piped(worker(world())), { env: PHONE })
      // The same stretch that the environment's page opens it at.
      const [from, to] = [Date.parse('2026-12-18T17:00:00Z'), Date.parse('2026-12-18T17:15:00Z')]
      const log = await host.mount('logs', lined ? { id: 'cour-prod' } : { id: 'cour-prod', from, to })
      await host.tick(1500)
      if (lined) await show(host, 'Every line')
      await host.tick(500)
      expect(pressed()).toBe(1)
      await host.unmount(log)
      opened = false
      await host.mount('env', { id: 'cour-prod' })
      await host.tick(1500)
      expect(read(host, 'unhidden')).toEqual([SAYS])
      // By the tab or from Home it opens as it was told last.
      const top = lined ? await host.mount('logs', { id: 'cour-prod' }) : null
      if (!lined) await host.press('open-log')
      await host.tick(1500)
      expect([lined, host.findAll('lines').length, pressed()]).toEqual([lined, lined ? 1 : 0, 2])
      expect(text()).not.toContain(SHOWN)
      if (top) await host.unmount(top)
      else await host.back()
      await host.tick(1500)
      expect(read(host, 'log')).toContain(HIDDEN)
      expect(tagged(host, 'unhidden')).toEqual([])
      // Once, however long it stays open.
      await host.tick(10 * MINUTE)
      expect(pressed()).toBe(2)
      if (!lined) host.dispose()
    }
  })
  it('is opened by the next reading of a log that stays open while the worker starts again, and by a pull at once', async () => {
    host = await app(piped(worker(world())), { env: PHONE })
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1500)
    expect([text().includes(HIDDEN), pressed()]).toEqual([true, 1])
    for (let i = 2; i < 5; i++) {
      opened = false
      let shown = 0
      const read0 = called(host, SAID).length
      for (let s = 0; s < 5 * 60 + 10; s++) {
        await host.tick(1000)
        if (text().includes(SHOWN)) shown++
      }
      // One reading finds it shut, and the next one, in its turn, is the person's: none is made for it.
      expect([shown <= 152, text().includes(HIDDEN), pressed()]).toEqual([true, true, i])
      expect(called(host, SAID).length - read0).toBeLessThanOrEqual(3)
    }
    opened = false
    await host.emit('said', 'refresh')
    for (let s = 0; s < 20; s++) {
      await host.tick(100)
      expect(text()).not.toContain(SHOWN)
    }
    expect(pressed()).toBe(5)
  })
  it('makes no page read twice, whatever stands under it: ten minutes over a log that left it shut', async () => {
    const calls = async (lined: boolean, over: string, env: typeof DESK | typeof PHONE) => {
      host = await app(piped(withHands(worker(mended()), () => [row()])), { env })
      await host.mount('logs', { id: 'cour-prod' })
      await host.tick(1500)
      if (lined) await show(host, 'Every line')
      await host.tick(500)
      opened = false
      await host.mount(over, { id: over === 'agent' ? String(row().id) : 'cour-prod' })
      await host.tick(1500)
      const had = called(host, SAID).length
      for (let i = 0; i < 10 * 60; i++) await host.tick(1000)
      const n = called(host, SAID).length - had
      // And none of them opens what nobody asked for.
      expect(pressed()).toBe(1)
      host.dispose()
      return n
    }
    for (const lined of [true, false])
      for (const env of [DESK, PHONE]) {
        // The agent's page reads every ten minutes, the environment's every one.
        expect([lined, env.width, (await calls(lined, 'agent', env)) <= 1]).toEqual([lined, env.width, true])
        expect([lined, env.width, (await calls(lined, 'env', env)) <= 11]).toEqual([lined, env.width, true])
      }
    host = await app(piped(worker(world())))
  })
  it('is asked for once by an answer, also where the worker says each time that it stayed shut', async () => {
    const w = piped(worker(world()))
    const said = w.more[SAID]
    w.more[SAID] = (p, h) => ({ ...(said(p, h) as Json), unhidden: WHY })
    host = await app(w, { env: PHONE })
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(2 * MINUTE)
    expect([pressed(), called(host, SAID).length]).toEqual([1, 1])
    await host.tick(8 * MINUTE)
    expect(pressed()).toBeLessThanOrEqual(5)
  })
  it('stays shut where nobody opens the log, whatever stands under the page', async () => {
    host = await app(piped(worker(world())), { env: PHONE })
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1500)
    const over = await host.mount('env', { id: 'cour-prod' })
    for (let i = 0; i < 5; i++) {
      opened = false
      await host.tick(4 * MINUTE)
      expect([read(host, 'unhidden'), pressed()]).toEqual([[SAYS], 1])
    }
    // Back at the log, it is the person's again.
    await host.unmount(over)
    await host.tick(1500)
    expect([text().includes(SHOWN), pressed()]).toEqual([false, 2])
  })
  it('is told of on an agent’s page, which reads once more after the log was opened', async () => {
    host = await app(piped(withHands(worker(mended()), () => [row()])), { env: DESK })
    await host.mount('agent', { id: String(row().id) })
    await host.tick(1500)
    expect(read(host, 'strips')).toEqual(expect.arrayContaining([SAYS, SHOWN]))
    expect(pressed()).toBe(0)
    await host.press('open-log')
    await host.tick(1500)
    // The same hours, and yet not the answer that the page had.
    expect([host.deck.at(-1)?.name, pressed()]).toEqual(['logs', 1])
    await host.back()
    await host.tick(1500)
    expect(read(host, 'strips')).toContain(HIDDEN)
    expect([tagged(host, 'unhidden'), text().includes(SHOWN), pressed()]).toEqual([[], false, 1])
  })
  it('is told of on Home in one line, where a press opens the log', async () => {
    for (const cell of [
      { size: 'M', w: 352, h: 118 },
      { size: 'L', w: 352, h: 252 },
    ] as const) {
      host = await app(piped(worker(world())))
      await host.mountWidget('repeats', { env: 'cour-prod' }, cell)
      await host.tick(1500)
      expect(read(host, 'unhidden')).toEqual(['A secret may stand in it. Open it to hide it'])
      expect(read(host, 'home-repeats').join(' ')).toContain(SHOWN)
      // In the medium one the warning takes the place of the second line of words.
      const drawn = JSON.stringify(host.find('said:bank')).match(/"maxLines":\d/g)
      expect(drawn?.includes('"maxLines":2')).toBe(cell.size === 'L')
      const { open, openParams } = host.find('home-repeats').props as Json
      expect([open, openParams, pressed()]).toEqual(['logs', { id: 'cour-prod' }, 0])
      if (cell.size === 'M') host.dispose()
    }
  })
})
it('says only that it couldn’t be read of a file that the log can’t open either', async () => {
  const why = '`.env` couldn’t be read whole, so a value kept there may be shown here.'
  host = await app(piped(worker(world()), why))
  const page = await host.mount('env', { id: 'cour-prod' })
  await host.tick(1500)
  expect(read(host, 'unhidden')).toEqual(['.env couldn’t be read whole, so a value kept there may be shown here.'])
  await host.unmount(page)
  await host.mountWidget('repeats', { env: 'cour-prod' }, { size: 'M', w: 352, h: 118 })
  await host.tick(1500)
  expect(read(host, 'unhidden')[0]).toBe('A secret may stand in it')
})
