/** A wide window: all it knows (M17), what it learnt (M18), what it is told (M19). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Clock, DAY, HOUR, MINUTE } from '../src/model/time'
import { day, ends } from '../src/model/words'
import { at, clockOf, memoryOf, NOW, SHOP, SITE, YOU } from './data'
import { app, called, find, gate, read, shown, type World, world } from './fake'
import { cellOf, type Drawn, drawn, headOf } from './widths'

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

  it('has room for the words of each column beside the pane, however wide the window is', async () => {
    /** The longest a column says on any day of the year: `until 1 Jan 2027`, and in January `28 Dec 2026`. */
    const longest: Record<string, string[]> = { last: [], told: [] }
    for (let now = NOW; now < NOW + 366 * DAY; now += DAY) {
      const moment = { clock: clockOf(now) as unknown as Clock, now }
      for (let days = 1; days < 8; days++) longest.told.push(ends(now + days * DAY, moment) ?? '')
      for (let days = 1; days < 40; days += 3) longest.last.push(day(moment, now - days * DAY))
    }
    const ids = ['text', 'where', 'said', 'last', 'told']
    for (const [width, gone] of [
      [900, ['said', 'last']],
      [948, ['said', 'last']],
      [980, ['said']],
      [1014, ['said']],
      [1110, []],
      [1179, []],
      [1194, ['said']],
      [1280, []],
      [1292, []],
      [1368, []],
      [1440, []],
      [1700, []],
    ] as [number, string[]][])
      for (const view of ['all', 'gone']) {
        const w = world()
        // Said last in another year.
        find(w, YOU, 'y10').stated_at = at(5, 28) - 365 * DAY
        await wide(0, w, width)
        if (view === 'gone') await host.press('show:gone')
        const columns = host.prop('table', 'columns') as Drawn[]
        const which = `${view}, ${width}`
        expect(
          columns.map((c) => c.id),
          which,
        ).toEqual(ids.filter((id) => !gone.includes(id)))
        const side = shown(host, 'chips') ? 0 : Number(host.prop('side', 'width')) + 1
        const { widths, past } = drawn(columns, width - side - 1 - Number(host.prop('pane', 'width')))
        expect(past, which).toBe(0)
        expect(widths.text, which).toBeGreaterThan(200)
        columns.forEach((c, i) => {
          expect(widths[c.id], `the head of ${c.id}, ${which}`).toBeGreaterThanOrEqual(headOf(c))
          // A memory's own words end in “…”: the pane has all of them.
          if (c.id === 'text') return
          for (const text of [...new Set([...rows().map((r) => r.cells[i]), ...(longest[c.id] ?? [])])])
            expect(widths[c.id], `“${text}” in ${c.id}, ${which}`).toBeGreaterThanOrEqual(cellOf(c, text))
        })
        if (view === 'all') expect(rows().map((r) => r.cells.at(-1))).toContain('not told any more')
        host.dispose()
      }
    await wide()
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

  it('how often each was said chooses among them only while its column is there', async () => {
    await wide()
    await host.filter('table', 'said', 6)
    expect(rows()).toHaveLength(1)
    // A tablet is turned, and turned back.
    await host.env({ width: 948 })
    expect(rows()).toHaveLength(46)
    await host.env({ width: 1368 })
    expect(rows()).toHaveLength(1)
  })

  it('a page that is turned back in the middle of an edit leaves it with its memory', async () => {
    const w = world()
    await wide(0, w)
    await host.filter('table', 'said', 6)
    await host.env({ width: 948 })
    // One that the filter would hide.
    await host.select('table', `${SHOP}/s5`)
    await host.press(`change:${SHOP}/s5`)
    await host.type('draft', 'Leo owns billing and refunds.')
    await host.env({ width: 1368 })
    expect(texts()).toEqual(['Ana wants small pull requests, one idea each.'])
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing. Ask him about invoices.'])
    expect(host.prop('draft', 'value')).toBe('Leo owns billing and refunds.')
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([
      { bank: SHOP, id: 's5', text: 'Leo owns billing and refunds.' },
    ])
    // It is what the person looks at until they go to another.
    expect(shown(host, 'draft')).toBe(false)
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing and refunds.'])
    await host.select('table', `${YOU}/y1`)
    expect(read(host, 'pane-at')).toEqual(['1 of 1'])
  })

  it.each([
    ['a place of the side', 1368, SITE],
    ['a kind of the side', 1368, 'note'],
    ['a place among the chips', 948, SITE],
    ['a kind among the chips', 948, 'note'],
  ])('%s, chosen in the middle of an edit, leaves it with its memory', async (_, width, to) => {
    await wide(0, world(), width)
    expect(shown(host, 'chips')).toBe(width < 1180)
    // Of none of the rows to come, nor beside one of them.
    await host.press(`show:${SHOP}`)
    await host.select('table', `${SHOP}/s5`)
    await host.press(`change:${SHOP}/s5`)
    await host.type('draft', 'Leo owns billing and refunds.')
    await host.press(`show:${to}`)
    expect(host.prop(`show:${to}`, 'selected')).toBe(true)
    expect(rows().length).toBeGreaterThan(0)
    expect(rows().map((r) => r.key)).not.toContain(`${SHOP}/s5`)
    expect(host.prop('table', 'selected')).toBeUndefined()
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing. Ask him about invoices.'])
    expect(host.prop('draft', 'value')).toBe('Leo owns billing and refunds.')
    // Back among its own, it is where it was.
    await host.press(`show:${SHOP}`)
    expect(host.prop('table', 'selected')).toBe(`${SHOP}/s5`)
    expect(host.prop('draft', 'value')).toBe('Leo owns billing and refunds.')
    await host.press(`show:${to}`)
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([
      { bank: SHOP, id: 's5', text: 'Leo owns billing and refunds.' },
    ])
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing and refunds.'])
    // With no edit open, a choice goes to the first there is.
    await host.press('show:all')
    await host.press(`show:${to}`)
    expect(host.prop('table', 'selected')).toBe(rows()[0].key)
  })

  it.each([
    ['nothing typed', false],
    ['words begun', true],
  ])('a page made again over no rows, %s: the first to come takes no edit’s place', async (_, begun) => {
    const said = 'Releases leave on Fridays, before 16:00.'
    const words = 'Releases leave on Thursdays.'
    const w = world()
    w.records[SITE] = []
    w.records[YOU] = [memoryOf('b1', said)]
    await wide(0, w)
    await host.press(`show:${SHOP}`)
    await host.select('table', `${SHOP}/s7`)
    await host.press(`change:${SHOP}/s7`)
    if (begun) await host.type('draft', words)
    await host.press(`show:${SITE}`)
    expect(rows()).toEqual([])
    // Too narrow for a table, and wide again.
    await host.env({ width: 880 })
    expect(shown(host, 'table')).toBe(false)
    await host.env({ width: 1368 })
    expect(rows()).toEqual([])
    expect(read(host, 'pane-text')).toEqual([said])
    if (!begun) {
      await host.press(`change:${SHOP}/s7`)
      await host.type('draft', words)
    }
    // The other one that says the same.
    await host.press(`show:${YOU}`)
    expect(rows().map((r) => r.key)).toEqual([`${YOU}/b1`])
    expect(host.prop('table', 'selected')).toBeUndefined()
    expect(read(host, 'pane-where')).toEqual(['acme/shop · releases'])
    expect(host.prop('draft', 'value')).toBe(words)
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([{ bank: SHOP, id: 's7', text: words }])
  })

  it('a page made again on one that is not among its rows begins on the first, with no edit open', async () => {
    await wide()
    await host.filter('table', 'said', 6)
    // With no room for that column its filter rests.
    await host.env({ width: 948 })
    await host.select('table', `${SHOP}/s5`)
    await host.env({ width: 880 })
    await host.env({ width: 1368 })
    expect(texts()).toEqual(['Ana wants small pull requests, one idea each.'])
    expect(host.prop('table', 'selected')).toBe(rows()[0].key)
    expect(read(host, 'pane-text')).toEqual(texts())
  })

  it('the words of one memory never reach another that is about the same', async () => {
    await wide()
    await host.select('table', `${SHOP}/s7`)
    await host.press(`change:${SHOP}/s7`)
    await host.type('draft', 'Releases leave on Thursdays.')
    await host.press(`also:${SHOP}/s6`)
    expect(read(host, 'pane-text')).toEqual(['Release 2.4 waits for #482.'])
    // No editor, and nothing that says it changed: there is no “Keep mine” to press.
    for (const tag of ['draft', 'meanwhile', 'mine', 'save']) expect(shown(host, tag), tag).toBe(false)
    await host.press(`change:${SHOP}/s6`)
    expect(host.prop('draft', 'value')).toBe('Release 2.4 waits for #482.')
    await host.type('draft', 'Release 2.4 is out.')
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([{ bank: SHOP, id: 's6', text: 'Release 2.4 is out.' }])
  })

  it('from a memory that is not in the table the next one is the first there', async () => {
    await wide()
    await host.press(`show:${SHOP}`)
    await host.select('table', `${SHOP}/s5`)
    await host.press(`change:${SHOP}/s5`)
    await host.press(`show:${SITE}`)
    await host.press('leave')
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing. Ask him about invoices.'])
    await host.shortcut('j')
    expect(host.prop('table', 'selected')).toBe(rows()[0].key)
  })

  it.each(['j', 'k'])('no row was beside it, and a search brings some late: %s', async (key) => {
    await wide()
    await host.press(`show:${SHOP}`)
    await host.select('table', `${SHOP}/s5`)
    await host.press(`change:${SHOP}/s5`)
    await host.type('wide-find', 'Ana')
    await host.press(`show:${SITE}`)
    expect(rows()).toEqual([])
    await host.press(`show:${YOU}`)
    const first = rows()[0].key
    await host.press('leave')
    expect(read(host, 'pane-text')).toEqual(['Leo owns billing. Ask him about invoices.'])
    await host.shortcut(key)
    expect(host.prop('table', 'selected')).toBe(key === 'j' ? first : undefined)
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
