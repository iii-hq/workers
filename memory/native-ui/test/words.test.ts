/** Words begun and not saved: they stay with their memory, wherever the person goes meanwhile. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, SHOP, YOU } from './data'
import { app, called, elsewhere, gate, read, shown, type World, world } from './fake'
import { cellOf, type Drawn } from './widths'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const WORDS = 'Releases leave on Thursdays.'
const S7 = `${SHOP}/s7`
const S6 = `${SHOP}/s6`
async function wide(w: World = world(), width = 1368) {
  host = await app(w, { env: { windowClass: 'wide', width, height: 900 } } as never)
  await host.mount('root')
  await host.tick(10)
}
const begin = async (key = S7, words = WORDS) => {
  await host.select('table', key)
  await host.press(`change:${key}`)
  await host.type('draft', words)
}
const cells = (key: string) =>
  (host.items('table') as { key: string; cells: unknown[] }[]).find((r) => r.key === key)?.cells
const wrote = () => called(host, 'memory::correct').map((c) => [c.id, c.text])
const theirs = async (w: World, fn: string, payload: Json) => {
  await elsewhere(host, w, fn, payload)
  await host.tick(160)
}

/** The columns with their widths, and whether the word has room where it is said. */
const fits = (id: string) => {
  const c = (host.prop('table', 'columns') as Drawn[]).find((c) => c.id === id) as Drawn
  expect(c.width).toBeGreaterThanOrEqual(cellOf(c, 'not saved'))
}

describe('words begun in the table', () => {
  const ways: [string, () => Promise<unknown>, () => Promise<unknown>][] = [
    ['another row', () => host.select('table', S6), () => host.select('table', S7)],
    ['the next one, by its key', () => host.shortcut('j'), () => host.shortcut('k')],
    ['the one before, by its key', () => host.shortcut('k'), () => host.shortcut('j')],
    ['one about the same', () => host.press(`also:${S6}`), () => host.select('table', S7)],
  ]
  it.each(ways)('%s, and back: they are there, and are saved', async (_, go, back) => {
    await wide()
    await begin()
    expect(host.prop('draft', 'autofocus')).toBe(true)
    await go()
    expect(read(host, 'pane-text')).not.toEqual(['Releases leave on Fridays, before 16:00.'])
    expect(shown(host, 'draft')).toBe(false)
    expect(cells(S7)?.[3]).toBe('not saved')
    fits('last')
    await back()
    expect(read(host, 'pane-text')).toEqual(['Releases leave on Fridays, before 16:00.'])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(shown(host, 'meanwhile')).toBe(false)
    // The keys that go through the table are not typed into it.
    expect(host.prop('draft', 'autofocus')).toBeFalsy()
    expect(host.focusRequests).toEqual([])
    // Till they are asked for.
    await host.tick(1000)
    await host.shortcut('e')
    await host.shortcut('e')
    const { id } = host.find('draft')
    expect(host.focusRequests).toMatchObject([{ node: id }, { node: id }])
    await host.press('save')
    expect(wrote()).toEqual([['s7', WORDS]])
    expect(shown(host, 'draft')).toBe(false)
    expect((host.items('table') as { cells: unknown[] }[]).flatMap((r) => r.cells)).not.toContain('not saved')
  })

  it('another view, a turned page and a search, and back', async () => {
    await wide()
    await begin()
    await host.select('view', 1)
    await host.tick(10)
    await host.select('view', 0)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.env({ windowClass: 'compact', width: 390 })
    await host.env({ windowClass: 'wide', width: 1368 })
    expect(read(host, 'pane-text')).toEqual(['Releases leave on Fridays, before 16:00.'])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.type('wide-find', 'peanuts')
    await host.tick(500)
    expect(host.items('table')).toHaveLength(1)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(wrote()).toEqual([])
  })

  it('of two memories, each has its own', async () => {
    await wide()
    await begin()
    await begin(S6, 'Release 2.4 is out.')
    await host.select('table', S7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.select('table', S6)
    expect(host.prop('draft', 'value')).toBe('Release 2.4 is out.')
    await host.press('save')
    expect(wrote()).toEqual([['s6', 'Release 2.4 is out.']])
    await host.select('table', S7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('an editor left as it was, or with nothing in it, just closes', async () => {
    await wide()
    for (const words of [
      'Releases leave on Fridays, before 16:00.',
      ' Releases leave on Fridays, before 16:00. ',
      '',
    ]) {
      await begin(S7, words)
      await host.select('table', S6)
      expect(cells(S7)?.[3]).toBe('Tue')
      await host.select('table', S7)
      expect(shown(host, 'draft')).toBe(false)
    }
    await host.press(`change:${S7}`)
    await host.select('view', 1)
    await host.select('view', 0)
    expect(shown(host, 'draft')).toBe(false)
  })

  it('“Leave it” drops them', async () => {
    await wide()
    await begin()
    await host.press('leave')
    expect(cells(S7)?.[3]).toBe('Tue')
    await host.select('table', S6)
    await host.select('table', S7)
    expect(shown(host, 'draft')).toBe(false)
    await host.press(`change:${S7}`)
    expect(host.prop('draft', 'value')).toBe('Releases leave on Fridays, before 16:00.')
  })

  it('typed while the ones before are being saved, they go on from those', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await wide(w)
    await begin()
    await host.press('save')
    await host.type('draft', 'Releases leave on Thursdays, before 16:00.')
    // Another one meanwhile: what is saved is not of it.
    await begin(S6, 'Release 2.4 is out.')
    open()
    await host.tick(200)
    expect(wrote()).toEqual([['s7', WORDS]])
    expect(host.prop('draft', 'value')).toBe('Release 2.4 is out.')
    const now = (host.items('table') as { key: string; cells: unknown[] }[]).find((r) => r.cells[0] === WORDS)
    expect(now?.cells[3]).toBe('not saved')
    await host.select('table', now?.key as string)
    expect(host.prop('draft', 'value')).toBe('Releases leave on Thursdays, before 16:00.')
    expect(shown(host, 'meanwhile')).toBe(false)
    expect(host.prop('save', 'enabled')).not.toBe(false)
    await host.press('save')
    expect(wrote().at(-1)?.[1]).toBe('Releases leave on Thursdays, before 16:00.')
  })

  it('it changed meanwhile: that is said on the way back, and nothing is written over by itself', async () => {
    const w = world()
    await wide(w)
    await begin()
    await host.select('table', S6)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' })
    await host.select('table', S7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(read(host, 'meanwhile').slice(0, 2)).toEqual(['IT CHANGED WHILE YOU WROTE', 'Releases leave on Mondays.'])
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.tick(700)
    await host.press('mine')
    await host.press('save')
    expect(wrote()).toEqual([['s7', WORDS]])
  })

  it('reworded in another app, which gives it another id, they are with the one it is now', async () => {
    const w = world()
    await wide(w)
    await begin()
    await host.select('table', S6)
    await theirs(w, 'memory::correct', {
      bank: SHOP,
      id: 's7',
      text: 'Releases leave on Mondays.',
      reason: 'reworded by the person',
      expected_memory: { revision: 3 },
      keep_count: true,
    })
    const now = (host.items('table') as { key: string; cells: unknown[] }[]).find(
      (r) => r.cells[0] === 'Releases leave on Mondays.',
    )
    expect(now?.key).not.toBe(S7)
    expect(now?.cells[3]).toBe('not saved')
    await host.select('table', now?.key as string)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(read(host, 'meanwhile')).toContain('Releases leave on Mondays.')
  })

  it('forgotten by somebody else, they can still be read and taken', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'pane-meta')).toEqual(['Forgotten just now. Kept on disk, told to nobody.'])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(read(host, 'meanwhile')).toEqual(['IT WAS FORGOTTEN WHILE YOU WROTE'])
    expect(host.prop('save', 'enabled')).toBe(false)
  })

  it('told in another place from the pane, they go there with it', async () => {
    await wide()
    await begin()
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(200)
    expect(called(host, 'memory::move')).toHaveLength(1)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.select('table', S6)
    const moved = (host.items('table') as { key: string; cells: unknown[] }[]).find((r) => r.cells[3] === 'not saved')
    expect(moved?.key).toBe('site-d4e5f6/s7')
    await host.select('table', 'site-d4e5f6/s7')
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(shown(host, 'meanwhile')).toBe(false)
  })

  it('a narrow table says so where it says how it is told', async () => {
    await wide(world(), 948)
    const ids = (host.prop('table', 'columns') as { id: string }[]).map((c) => c.id)
    expect(ids).toEqual(['text', 'where', 'told'])
    expect(cells(S7)?.[2]).toBe('if it comes up')
    await begin()
    expect(cells(S7)?.[2]).toBe('not saved')
    fits('told')
  })

  it('are nowhere but here', async () => {
    await wide()
    await begin()
    await host.select('table', S6)
    expect(JSON.stringify([host.requests, host.storage, host.saved])).not.toContain('Thursdays')
  })
})

describe('words begun in a list', () => {
  const page = async (name: string, w: World = world(), params: Json = {}) => {
    host = await app(w, { env: { windowClass: 'compact', width: 390, height: 844 } } as never)
    const at = await host.mount(name, params as never)
    await host.tick(10)
    return at
  }

  it('a row closed, another opened, and the first again', async () => {
    await page('root')
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press(`text:${S7}`)
    expect(shown(host, 'draft')).toBe(false)
    expect(read(host, `row:${S7}`)).toContain('not saved')
    await host.press(`text:${S6}`)
    expect(shown(host, 'draft')).toBe(false)
    // Another place, and back.
    await host.press(`place:${YOU}`)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('save')
    expect(wrote()).toEqual([['s7', WORDS]])
    expect(read(host, 'book')).not.toContain('not saved')
  })

  it('in the week, the line under it says so', async () => {
    await page('week')
    const key = `${YOU}/y4`
    // The first of the day is open already.
    await host.press(`change:${key}`)
    await host.type('draft', 'Ana is away until 4 January.')
    await host.press(`text:${key}`)
    expect(shown(host, 'draft')).toBe(false)
    expect(read(host, `day:${key}`)[2]).toBe('You · not saved')
    await host.press(`text:${key}`)
    expect(host.prop('draft', 'value')).toBe('Ana is away until 4 January.')
  })

  it('go with it to its own page, and are there the next time', async () => {
    await page('find')
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    expect(host.prop(`text:${S7}`, 'subtitle')).toBe('acme/shop · not saved')
    const first = await host.mount('memory', { bank: SHOP, id: 's7' } as never)
    await host.tick(10)
    expect(host.findAll('draft').map((n) => n.props?.value)).toEqual([WORDS, WORDS])
    await host.unmount(first)
    const second = await host.mount('memory', { bank: SHOP, id: 's7' } as never)
    await host.tick(10)
    expect(host.findAll('draft').at(-1)?.props?.value).toBe(WORDS)
    await host.unmount(second)
    await host.press('leave')
    expect(shown(host, 'draft')).toBe(false)
  })

  it('a page left as it was is not in the middle of an edit the next time', async () => {
    const first = await page('memory', world(), { bank: SHOP, id: 's7', edit: true })
    expect(host.prop('draft', 'value')).toBe('Releases leave on Fridays, before 16:00.')
    await host.unmount(first)
    await host.mount('memory', { bank: SHOP, id: 's7' } as never)
    await host.tick(10)
    expect(shown(host, 'draft')).toBe(false)
  })

  it('forgotten by the person, they are dropped, and don’t come back with it', async () => {
    const w = world()
    const first = await page('memory', w, { bank: SHOP, id: 's8' })
    await host.press('change')
    await host.type('draft', '#471 was reviewed by Mira.')
    await host.unmount(first)
    const ending = await host.mount('ending')
    await host.tick(700)
    expect(read(host, 'fate')[0]).toBe('#471 needs a second review from Mira.')
    await host.press('drop')
    await host.tick(10)
    await host.unmount(ending)
    await host.mount('memory', { bank: SHOP, id: 's8' } as never)
    await host.tick(700)
    expect(shown(host, 'draft')).toBe(false)
    await host.press('bring-back')
    await host.tick(700)
    expect(shown(host, 'draft')).toBe(false)
    await host.press('change')
    expect(host.prop('draft', 'value')).toBe('#471 needs a second review from Mira.')
  })
})

describe('words begun in “Tell it something”', () => {
  const sheet = async (params: Json = {}) => {
    const at = await host.mount('new', params as never)
    await host.tick(10)
    return at
  }

  it('are there when it is opened again, with how they are to be told', async () => {
    host = await app(world())
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.select('told', 'end')
    await host.press('pick:A week from now')
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    const told = read(host, 'told')
    await host.unmount(first)
    // From another place.
    const second = await sheet({ bank: YOU })
    expect(host.prop('text', 'value')).toBe('The office is closed on Monday.')
    expect(read(host, 'told')).toEqual(told)
    await host.press('remember')
    expect(called(host, 'memory::save')).toMatchObject([
      { text: 'The office is closed on Monday.', tags: ['transient'], bank: 'site-d4e5f6' },
    ])
    await host.unmount(second)
    await sheet()
    expect(host.prop('text', 'value')).toBe('')
  })

  it('closed while they are being saved: the next one begins with nothing', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.unmount(first)
    open()
    await host.tick(200)
    expect(called(host, 'memory::save')).toHaveLength(1)
    await sheet({ bank: SHOP })
    expect(host.prop('text', 'value')).toBe('')
  })

  it('with the one they take the place of', async () => {
    host = await app(world())
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.select('keep', 1)
    await host.unmount(first)
    await sheet({ bank: SHOP })
    // At once: it is not remembered as one more meanwhile.
    expect(host.prop('keep', 'selected')).toBe(1)
    await host.tick(700)
    expect(host.prop('keep', 'selected')).toBe(1)
    await host.press('remember')
    expect(called(host, 'memory::supersede')).toMatchObject([{ id: 's5' }])
  })

  it('taken away by the person, nothing is kept', async () => {
    host = await app(world())
    const first = await sheet()
    await host.type('text', 'Ana drinks tea.')
    await host.type('text', '')
    await host.unmount(first)
    await sheet()
    expect(host.prop('text', 'value')).toBe('')
    expect(shown(host, 'ideas')).toBe(true)
  })
})
