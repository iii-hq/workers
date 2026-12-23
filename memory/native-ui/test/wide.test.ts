/** A wide window: all it knows (M17), what it learnt (M18), what it is told (M19). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { HOUR, MINUTE } from '../src/model/time'
import { SHOP, SITE, YOU } from './data'
import { app, called, find, gate, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function wide(view?: number, w: World = world(), width = 1368) {
  host = await app(w, { env: { windowClass: 'wide', width, height: 900 } } as never)
  await host.mount('root')
  if (view) await host.select('view', view)
  await host.tick(10)
}
const rows = () => host.items('table') as { key: string; cells: unknown[] }[]
const texts = () => rows().map((r) => r.cells[0])

describe('all it knows', () => {
  it('a table, the newest first, and the first of them beside it', async () => {
    await wide()
    expect(host.prop('memory', 'subtitle')).toBe('46 memories, 5 rules')
    expect(rows()).toHaveLength(46)
    expect(rows()[0].cells).toEqual(['Ana is away from 24 December to 4 January.', YOU, 1, '14:05', 'if it comes up'])
    expect(read(host, 'pane').slice(0, 4)).toEqual([
      'You · calendar',
      '1 of 46',
      'Ana is away from 24 December to 4 January.',
      'Said once, today',
    ])
  })

  it('has room for all of its columns beside the pane, however narrow a wide window is', async () => {
    for (const [width, all] of [
      [900, 4],
      [1014, 4],
      [1100, 5],
      [1368, 5],
    ]) {
      await wide(0, world(), width)
      const columns = host.prop('table', 'columns') as { id: string; width: number }[]
      expect(columns).toHaveLength(all)
      const side = shown(host, 'chips') ? 0 : 208
      const room = width - side - Number(host.prop('pane', 'width'))
      expect(columns.reduce((n, c) => n + c.width, 0)).toBeLessThan(room)
      expect(columns[0].width).toBeGreaterThan(200)
    }
  })

  it('one that ended does not run out: the title of the column counts as the side does', async () => {
    await wide()
    const told = (host.prop('table', 'columns') as { id: string; summary?: { text?: string } }[]).find(
      (c) => c.id === 'told',
    )
    expect(told?.summary?.text).toBe('5 run out')
    expect(read(host, 'show:ending')).toEqual(['Running out', '5'])
    const marked = (host.items('table') as { cells: unknown[]; tones?: (string | null)[] }[]).filter(
      (r) => r.tones?.[4] === 'attention',
    )
    expect(marked).toHaveLength(5)
    expect(marked.every((r) => String(r.cells[4]).startsWith('until '))).toBe(true)
  })

  it('the side shows a place or a kind, with how many there are', async () => {
    await wide()
    expect(read(host, `show:${SITE}`)).toEqual(['acme/site', '6'])
    await host.press(`show:${SITE}`)
    expect(rows()).toHaveLength(6)
    await host.press('show:ending')
    expect(texts()).toContain('#471 needs a second review from Mira.')
    await host.filter('table', 'where', SHOP)
    expect(rows()).toHaveLength(22)
    await host.filter('table', 'where', SHOP)
    expect(rows()).toHaveLength(46)
    await host.filter('table', 'said', 6)
    expect(texts()).toEqual(['Ana wants small pull requests, one idea each.'])
  })

  it('an answer takes you to the next one', async () => {
    await wide()
    await host.select('table', `${SHOP}/s10`)
    expect(read(host, 'pane-at')).toEqual(['3 of 46'])
    await host.press(`right:${SHOP}/s10`)
    expect(read(host, 'pane-text')).toEqual(['warehouse-api is slow around noon on Fridays.'])
    await host.press(`forget:${SHOP}/s1`)
    expect(read(host, 'pane-text')).toEqual(['The stock sync runs every 15 minutes and gives up after 30 seconds.'])
  })

  it('by the keys', async () => {
    const w = world()
    await wide(0, w)
    await host.shortcut('j')
    await host.shortcut('j')
    await host.shortcut('k')
    expect(read(host, 'pane-at')).toEqual(['2 of 46'])
    await host.shortcut('y')
    expect(find(w, SHOP, 's3').corroboration).toBe(1)
    expect(read(host, 'pane-text')).toEqual(['Postgres is backed up every 6 hours.'])
    // The next one came by itself.
    await host.tick(500)
    await host.shortcut('e')
    expect(shown(host, 'draft')).toBe(true)
  })

  it('after midnight the rows say yesterday, before all of it is read again too', async () => {
    const w = world()
    await wide(0, w)
    const last = () => rows().find((r) => r.key === `${SHOP}/s3`)?.cells[3]
    expect(last()).toBe('13:40')
    await host.tick(9 * HOUR + 33 * MINUTE)
    const held = gate()
    w.wait = (fn) => (fn === 'memory::list' ? held.hold : undefined)
    await host.tick(2 * MINUTE)
    await host.press(`right:${YOU}/y4`)
    expect(last()).toBe('yesterday')
    held.open()
    await host.tick(500)
    expect(last()).toBe('yesterday')
  })

  it('a title sorts, and again turns it', async () => {
    await wide()
    await host.sort('table', 'said')
    expect(host.prop('table', 'sort')).toEqual({ id: 'said', dir: 'desc' })
    expect(texts()[0]).toBe('Ana wants small pull requests, one idea each.')
    await host.sort('table', 'said')
    expect(host.prop('table', 'sort')).toEqual({ id: 'said', dir: 'asc' })
  })

  it('what is forgotten, and back', async () => {
    await wide()
    await host.press('show:gone')
    expect(rows()[0].cells.slice(2)).toEqual([null, 'today', expect.any(String)])
    await host.select('table', `${SHOP}/x5`)
    expect(read(host, 'pane-meta')).toEqual(['Forgotten Mon. Kept on disk, told to nobody.'])
    await host.press('pane-back')
    expect(called(host, 'memory::update')).toEqual([
      { bank: SHOP, id: 'x5', expected_memory: { revision: 2 }, again: true },
    ])
  })

  it('a search with nothing says so', async () => {
    await wide()
    await host.type('wide-find', 'helicopter')
    expect(read(host, 'table-none')).toEqual(['Nothing about “helicopter”.'])
  })

  it('with less room, the side is a line of chips; with much less, the phone’s book', async () => {
    await wide(0, world(), 1000)
    expect(shown(host, 'side')).toBe(false)
    await host.press(`show:${SITE}`)
    expect(rows()).toHaveLength(6)
    host.dispose()
    await wide(undefined, world(), 800)
    expect(shown(host, 'book')).toBe(true)
  })
})

describe('what it learnt', () => {
  it('five weeks of days, and the last seven lit', async () => {
    await wide(1)
    expect(host.prop('far-bars', 'series')).toHaveLength(2)
    expect((host.prop('far-bars', 'series') as number[][])[0]).toHaveLength(35)
    expect((host.prop('far-bars', 'tones') as string[][])[0].filter((t) => t === 'success')).toHaveLength(7)
    expect(read(host, 'span-learnt')).toEqual(['17'])
    expect(read(host, 'span-said')).toEqual(['learnt in 7 days'])
    expect(read(host, 'span-head')).toEqual(['17 LEARNT, 5 DROPPED'])
  })

  it('which chat taught what to which place, and only its lines', async () => {
    await wide(1)
    const [chats] = host.prop('flow', 'columns') as { id: string; label: string; detail: string }[][]
    expect(chats[0]).toEqual({ id: 'chat PR digest', label: 'PR digest', detail: '5' })
    await host.select('flow', 'chat Release 2.4')
    expect(read(host, 'span-head')).toEqual(['4 LEARNT, 0 DROPPED'])
    await host.select('flow', 'chat Release 2.4')
    expect(read(host, 'span-head')).toEqual(['17 LEARNT, 5 DROPPED'])
  })

  it('a day by its bar, a span by its name', async () => {
    await wide(1)
    await host.select('far-bars', 33)
    expect(read(host, 'span-said')).toEqual(['learnt yesterday'])
    await host.select('span', 2)
    expect(read(host, 'span-said')).toEqual(['learnt in 5 weeks'])
  })

  it('all of one is among what it knows', async () => {
    await wide(1)
    await host.press(`all:${YOU}/y4`)
    expect(host.prop('view', 'selected')).toBe(0)
    expect(read(host, 'pane-text')).toEqual(['Ana is away from 24 December to 4 January.'])
  })
})

describe('what it is told', () => {
  it('before a question: what every chat gets, and nothing is off', async () => {
    await wide(2)
    expect(read(host, 'head')).toEqual(['Every chat is told 1 memory'])
    expect(read(host, 'fits')).toEqual(['As a new chat in acme/shop. Everything fits. Nothing was cut.'])
    expect(read(host, 'told-text')).toContain('WITH ITS FIRST MESSAGE')
    expect(read(host, 'told-text')).not.toContain('WITH THIS QUESTION')
  })

  it('the side that says why has a width of its own: a long text beside it takes none of it', async () => {
    for (const [width, side] of [
      [1354, 609],
      [900, 405],
      [0, 480],
    ]) {
      await wide(2, world(), width)
      expect([host.prop('told-why', 'width'), host.prop('told-why', 'weight')]).toEqual([side, undefined])
      expect(host.prop('told-text', 'weight')).toBe(1)
      host.dispose()
    }
    await wide(2)
  })

  it('why on one side, the very text on the other', async () => {
    await wide(2)
    await host.type('question', 'Why did the stock sync fail?')
    await host.tick(400)
    expect(read(host, 'head')).toEqual(['It will be told 3 memories'])
    expect(host.prop('message', 'text')).toMatch(/^<memory>/)
    expect(host.prop('message', 'highlight')).toBeUndefined()
    await host.press(`line:${SHOP}/s2`)
    expect(host.prop('message', 'highlight')).toEqual([3])
    expect(read(host, 'fits')).toEqual(['As a new chat in acme/shop. Everything fits. Nothing was cut.'])
  })
})
