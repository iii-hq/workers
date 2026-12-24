/** The words of a log where a value of a secret may stand among them: each page that draws them by itself says so. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, PHONE, read, tagged, type Worker, worker } from './fake'
import { BEGAN, hand, mended, withHands } from './hands'
import { answerLines, answerSaid, LOGS } from './logs'
import { iso, type Json, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())

const SAID = 'iii-cloud::logs::said'
const WHY = "`.env` wasn't opened, so a value kept there may be shown here."
const SAYS = `.env wasn't opened, so a value kept there may be shown here. Open the log to hide it.`
const [SHOWN, HIDDEN] = ['the bank refused copper-lantern', 'the bank refused [redacted]']

/** A project whose `.env` is a pipe of 1Password's: opened once somebody asks, and hidden for all from then on. */
function piped(w: Worker, why: string = WHY): Worker {
  let opened = false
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
const text = () => read(host).join(' ')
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
