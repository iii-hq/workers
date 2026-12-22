/** Finding one (M14): the map, the kinds, a search over what is told and what is not. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { finder } from '../src/model/find'
import { SHOP, SITE, YOU } from './data'
import { app, called, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function find(params: object = {}, w: World = world()) {
  host = await app(w)
  await host.mount('find', params as never)
}
const label = () => read(host, 'label')[0]
const tiles = () =>
  (host.prop('map', 'items') as { label: string; value: number }[]).map((t) => `${t.label} ${t.value}`)

describe('find', () => {
  it('what it is made of, by place, then by subject inside one', async () => {
    await find()
    expect(tiles()).toEqual(['You 15', 'acme/shop 22', 'site 6', 'Reviewer 3'])
    expect(label()).toBe('46 MEMORIES')
    await host.select('map', SHOP)
    expect(label()).toBe('22 IN ACME/SHOP')
    expect(read(host, 'who')).toEqual(['Told only in chats that work in this repository.'])
    await host.open('map', SHOP)
    expect(tiles()[0]).toBe('releases 5')
    expect(tiles().at(-1)).toMatch(/ 1$/)
    await host.select('map', 'releases')
    expect(label()).toBe('5 ABOUT RELEASES')
    await host.press('inside')
    expect(tiles()).toHaveLength(4)
    expect(label()).toBe('46 MEMORIES')
  })

  it('the kinds worth a look', async () => {
    await find()
    await host.press('view:note')
    expect(label()).toBe('4 MEMORIES')
    await host.press('view:ending')
    expect(read(host, `row:${SHOP}/s8`)).toEqual([
      '#471 needs a second review from Mira.',
      'acme/shop · Said once, Sun · until Sun',
    ])
  })

  it('a word finds it in what is told and in what is not, and says where', async () => {
    await find()
    await host.type('search', 'fri')
    expect(label()).toMatch(/^\d FOUND$/)
    expect(read(host, 'found')).toContain('Releases leave on **Fridays**, before 16:00.')
    expect(host.prop('where', 'labels')).toEqual(['You', 'acme/shop'])
    await host.select('where', 1)
    expect(read(host, 'found')).not.toContain('Ana does not take meetings on **Friday** afternoons.')
    await host.type('search', 'freeze')
    expect(read(host, `gone:${SHOP}/x4`)).toEqual([
      'The freeze starts at 17:00.',
      'acme/shop · replaced Tue by “Releases leave on Fridays, before 16:00.”',
    ])
  })

  it('a forgotten one comes back from here', async () => {
    await find({ view: 'gone' })
    expect(label()).toBe('NOT TOLD ANY MORE')
    expect(read(host, `gone:${SHOP}/x5`)).toEqual([
      'Leo is away until 11 December.',
      'acme/shop · forgotten Mon',
      'Bring back',
    ])
    expect(host.prop(`back:${SHOP}/x4`, 'visible')).toBe(false)
    await host.press(`back:${SHOP}/x5`)
    expect(called(host, 'memory::update')).toEqual([
      { bank: SHOP, id: 'x5', expected_memory: { revision: 2 }, again: true },
    ])
    expect(shown(host, `gone:${SHOP}/x5`)).toBe(false)
    expect(host.toasts[0]).toMatchObject({ text: 'It is back. New chats are told it.' })
  })

  it('nothing found offers to say it', async () => {
    await find({ query: 'helicopter' })
    await host.tick(1)
    expect(read(host, 'none')[0]).toBe('Nothing about “helicopter”')
    await host.press('none-new')
    expect(host.deck.at(-1)).toMatchObject({ name: 'new' })
  })

  it('opened from a place, it starts there', async () => {
    await find({ bank: SITE })
    expect(label()).toBe('6 IN ACME/SITE')
    await host.press(`text:${SITE}/t2`)
    expect(shown(host, `open:${SITE}/t2`)).toBe(true)
    expect(shown(host, `open:${YOU}/y1`)).toBe(false)
  })

  it('accents and case do not count', async () => {
    host = await app(world())
    const ana = { key: 'k', text: 'Ana lives in São Paulo', about: ['Ana'] }
    expect(finder('sao PAU')(ana)).toBe(true)
    expect(finder('aulo x')(ana)).toBe(false)
    // Its words are read again when it says something else.
    expect(finder('rio')({ ...ana, text: 'Ana lives in Rio' })).toBe(true)
  })
})
