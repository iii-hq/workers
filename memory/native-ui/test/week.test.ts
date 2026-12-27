/** What it learnt (M11 B): the days, and the memories of the one picked, one at a time. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SHOP, YOU } from './data'
import { app, called, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function week(w: World = world()) {
  host = await app(w)
  await host.mount('week')
}

describe('the week', () => {
  it('a bar a day, up what came and down what left, today picked', async () => {
    await week()
    const [learnt, dropped] = host.prop('bars', 'series') as number[][]
    expect(learnt).toHaveLength(14)
    expect([learnt[13], dropped[13]]).toEqual([5, 2])
    expect(host.prop('bars', 'selected')).toBe(13)
    expect(read(host, 'learnt')).toEqual(['5'])
    expect(read(host, 'tail')).toEqual(['2 dropped or replaced · 17 in the last 7 days'])
    expect(read(host, 'look')).toEqual(['Two answers about backup', 'and 4 more to look at'])
  })

  it('one at a time: an answer opens the next one', async () => {
    await week()
    expect(shown(host, `open:${YOU}/y4`)).toBe(true)
    await host.press(`right:${YOU}/y4`)
    expect(shown(host, `open:${YOU}/y4`)).toBe(false)
    expect(shown(host, `open:${SHOP}/s3`)).toBe(true)
    await host.press(`forget:${SHOP}/s3`)
    expect(shown(host, `open:${SHOP}/s10`)).toBe(true)
  })

  it('what was replaced shows what changed; what was forgotten can come back', async () => {
    await week()
    expect(read(host, `dropped:${SHOP}/x1`)).toContain('acme/shop · new words, from “Fix the stock sync”')
    expect(shown(host, `text:${SHOP}/s1`)).toBe(false)
    await host.press(`back:${YOU}/x3`)
    expect(called(host, 'memory::update')).toEqual([
      { bank: YOU, id: 'x3', expected_memory: { revision: 2 }, again: true },
    ])
  })

  it('another day, by its bar', async () => {
    await week()
    await host.select('bars', 12)
    expect(read(host, 'learnt')).toEqual(['4'])
    expect(read(host, 'days')).toContain('learnt yesterday')
    expect(read(host, `dropped:${SHOP}/x8`)).toContain('acme/shop · dropped in the nightly tidy-up')
    await host.select('bars', 0)
    expect(shown(host, 'nothing')).toBe(true)
  })

  it('what is worth a look is a tap away', async () => {
    await week()
    await host.press('look')
    expect(host.deck.at(-1)).toMatchObject({ name: 'tidy' })
  })
})
