/** Words begun and not saved: they stay with their memory, wherever the person goes meanwhile. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, memoryOf, NOW, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, elsewhere, find, gate, read, shown, undoing, type World, world } from './fake'
import { cellOf, type Drawn } from './widths'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const WORDS = 'Releases leave on Thursdays.'
const OLD = 'Releases leave on Fridays, before 16:00.'
const STAY = 'Your words stay here, to read and copy.'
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
    expect(read(host, 'meanwhile')).toEqual(['IT WAS FORGOTTEN WHILE YOU WROTE', STAY])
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

describe('words over a memory that becomes another one', () => {
  const SITE7 = `${SITE}/s7`
  const NEW1 = `${SHOP}/new1`
  const MONDAYS = 'Releases leave on Mondays.'
  const page = async (name: string, w: World = world(), params: Json = {}) => {
    host = await app(w, { env: { windowClass: 'compact', width: 390, height: 844 } } as never)
    const at = await host.mount(name, params as never)
    await host.tick(10)
    return at
  }
  const reworded = (w: World, id = 's7', text = MONDAYS) =>
    theirs(w, 'memory::correct', {
      bank: SHOP,
      id,
      text,
      reason: 'reworded by the person',
      expected_memory: { revision: find(w, SHOP, id).revision },
      keep_count: true,
    })
  /** Somebody else writes, and nothing tells it. */
  const unseen = (w: World, fn: string, payload: Json) => answersOf(w)[fn](payload, host)
  const moveTo = async (name: string) => {
    await host.select('told', 'where')
    await host.press(`pick:${name}`)
    await host.tick(200)
  }
  const marked = () =>
    (host.items('table') as { key: string; cells: unknown[] }[])
      .filter((r) => r.cells.includes('not saved'))
      .map((r) => r.key)
  const field = () => host.find('draft').id

  it('reworded elsewhere, read, and then moved here: they go along each time', async () => {
    const w = world()
    await wide(w)
    await begin()
    const editor = field()
    await reworded(w)
    // The pane goes with them: it is the same field, and says what changed.
    expect(read(host, 'pane-text')).toEqual([MONDAYS])
    expect(read(host, 'meanwhile').slice(0, 2)).toEqual(['IT CHANGED WHILE YOU WROTE', MONDAYS])
    expect(marked()).toEqual([NEW1])
    await host.tick(700)
    await host.press('mine')
    await moveTo('acme/site')
    expect(marked()).toEqual([`${SITE}/new1`])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(field()).toBe(editor)
    // From another row it is found again.
    await host.select('table', S6)
    await host.select('table', `${SITE}/new1`)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([{ bank: SITE, id: 'new1', text: WORDS }])
    await host.press('show:gone')
    expect(marked()).toEqual([])
  })

  it('reworded elsewhere, read and saved, what is typed on meanwhile goes on from there', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await wide(w)
    await begin()
    await reworded(w)
    await host.tick(700)
    await host.press('mine')
    const editor = field()
    await host.press('save')
    const more = 'Releases leave on Thursdays, before 16:00.'
    await host.type('draft', more)
    open()
    await host.tick(200)
    expect([field(), host.prop('draft', 'value'), shown(host, 'meanwhile')]).toEqual([editor, more, false])
    expect(read(host, 'pane-text')).toEqual([WORDS])
    await host.press('save')
    expect(wrote()).toEqual([
      ['new1', WORDS],
      ['new2', more],
    ])
  })

  it.each([
    ['in the pane', true],
    ['on its page', false],
  ])('moved here, and the same sentence told again where it was: that is another one, %s', async (_, inPane) => {
    const w = world()
    if (inPane) await wide(w)
    else await page('memory', w, { bank: SHOP, id: 's7' })
    if (inPane) await begin()
    await moveTo('acme/site')
    if (!inPane) {
      await host.press('change')
      await host.type('draft', WORDS)
    }
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
    expect(host.prop('draft', 'value')).toBe(WORDS)
    if (inPane) {
      expect(read(host, 'pane-where')).toEqual(['acme/site · releases'])
      expect(marked()).toEqual([SITE7])
      await host.select('table', S7)
      expect(shown(host, 'draft')).toBe(false)
      await host.select('table', SITE7)
    }
    await host.press('save')
    expect(called(host, 'memory::correct')).toMatchObject([{ bank: SITE, id: 's7', text: WORDS }])
    expect([find(w, SHOP, 's7').text, find(w, SHOP, 's7').invalid_at]).toEqual([OLD, undefined])
  })

  const away: [string, (w: World) => void, string, string][] = [
    [
      'reworded twice',
      (w) => {
        const more = { bank: SHOP, reason: 'x', keep_count: true }
        const say = (id: string, text: string) =>
          unseen(w, 'memory::correct', {
            ...more,
            id,
            text,
            expected_memory: { revision: find(w, SHOP, id).revision },
          })
        say('s7', 'Releases leave on Tuesdays.')
        say('new1', MONDAYS)
      },
      `${SHOP}/new2`,
      MONDAYS,
    ],
    [
      'moved',
      (w) => {
        const expected_memory = { revision: find(w, SHOP, 's7').revision }
        unseen(w, 'memory::move', { id: 's7', from: SHOP, to: SITE, expected_memory })
      },
      SITE7,
      OLD,
    ],
  ]
  it.each(away)('%s elsewhere while the app was away: it finds them by reading', async (_, change, key, text) => {
    const w = world()
    await wide(w)
    await begin()
    await host.select('table', S6)
    await host.env({ online: false })
    change(w)
    await host.env({ online: true })
    await host.tick(200)
    expect(marked()).toEqual([key])
    await host.select('table', key)
    expect(read(host, 'pane-text')).toEqual([text])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(shown(host, 'meanwhile')).toBe(text !== OLD)
  })

  it('forgotten elsewhere while the app was away: they stay with it, and it says so', async () => {
    const w = world()
    await wide(w)
    await begin()
    await host.env({ online: false })
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await host.env({ online: true })
    await host.tick(200)
    expect(read(host, 'meanwhile')).toEqual(['IT WAS FORGOTTEN WHILE YOU WROTE', STAY])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('show:gone')
    expect(marked()).toEqual([S7])
    await host.press('pane-back')
    await host.tick(700)
    await host.press('save')
    expect(wrote()).toEqual([['s7', WORDS]])
  })

  it('moved elsewhere, which it is told in two steps', async () => {
    const w = world()
    await wide(w)
    await begin()
    const expected_memory = { revision: find(w, SHOP, 's7').revision }
    unseen(w, 'memory::move', { id: 's7', from: SHOP, to: SITE, expected_memory })
    for (const bank of [SHOP, SITE]) {
      await host.emitObserved('memory::on-item-changed', { event_type: 'updated', bank, memory: { id: 's7' } } as never)
      await host.tick(200)
    }
    expect(read(host, 'pane-where')).toEqual(['acme/site · releases'])
    expect([host.prop('draft', 'value'), shown(host, 'meanwhile')]).toEqual([WORDS, false])
  })

  it('a Save refused before it was told of the change shows what it says now', async () => {
    const w = world()
    await wide(w)
    await begin()
    unseen(w, 'memory::correct', {
      bank: SHOP,
      id: 's7',
      text: MONDAYS,
      reason: 'x',
      expected_memory: { revision: find(w, SHOP, 's7').revision },
      keep_count: true,
    })
    await host.press('save')
    await host.tick(200)
    expect(host.toasts[0]).toMatchObject({ text: 'It changed meanwhile. This is what it says now.' })
    expect(read(host, 'pane-text')).toEqual([MONDAYS])
    expect(read(host, 'meanwhile').slice(0, 2)).toEqual(['IT CHANGED WHILE YOU WROTE', MONDAYS])
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('reworded elsewhere and taken back there, they are with it as it was', async () => {
    const w = world()
    await wide(w)
    await begin()
    await reworded(w)
    const [s7, new1] = [find(w, SHOP, 's7'), find(w, SHOP, 'new1')]
    await theirs(w, 'memory::restore', {
      memories: [
        { bank: SHOP, id: 'new1', revision: new1.revision },
        { bank: SHOP, id: 's7', revision: s7.revision, to: Number(s7.revision) - 1 },
      ],
    })
    expect(read(host, 'pane-text')).toEqual([OLD])
    expect([host.prop('draft', 'value'), shown(host, 'meanwhile')]).toEqual([WORDS, false])
    expect(marked()).toEqual([S7])
  })

  it('one that took its place, learnt another day, is not it', async () => {
    const w = world()
    await wide(w)
    await begin()
    const [s7, s6] = [find(w, SHOP, 's7'), find(w, SHOP, 's6')]
    await theirs(w, 'memory::supersede', {
      bank: SHOP,
      id: 's7',
      superseded_by: 's6',
      expected_memory: { revision: s7.revision },
      expected_superseded_by: { revision: s6.revision },
    })
    expect(marked()).toEqual([])
    expect(read(host, 'meanwhile')).toEqual(['IT WAS REPLACED WHILE YOU WROTE', s6.text, 'Keep mine', 'Take these'])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.tick(700)
    await host.press('pane-now')
    expect(read(host, 'pane-text')).toEqual([s6.text])
    expect(shown(host, 'draft')).toBe(false)
    await host.press('show:gone')
    expect(marked()).toEqual([S7])
  })

  it('into one with words of its own: each keeps its own', async () => {
    const w = world()
    // Learnt in the same instant, as two of one message are.
    find(w, SHOP, 's6').created_at = find(w, SHOP, 's7').created_at
    await wide(w)
    await begin()
    await begin(S6, 'Release 2.4 is out.')
    await theirs(w, 'memory::supersede', {
      bank: SHOP,
      id: 's7',
      superseded_by: 's6',
      expected_memory: { revision: find(w, SHOP, 's7').revision },
      expected_superseded_by: { revision: find(w, SHOP, 's6').revision },
    })
    expect(host.prop('draft', 'value')).toBe('Release 2.4 is out.')
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('show:gone')
    await host.select('table', S7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it.each([
    ['moved there and told again here, before', false],
    ['told there by itself, at that very instant', true],
  ])('forgotten elsewhere, the same sentence in another place is not it: %s', async (_, now) => {
    const w = world()
    await wide(w)
    if (!now) {
      const expected_memory = { revision: find(w, SHOP, 's7').revision }
      await theirs(w, 'memory::move', { id: 's7', from: SHOP, to: SITE, expected_memory })
      await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
      expect(find(w, SITE, 's7').created_at).toBe(find(w, SHOP, 's7').created_at)
    }
    await begin()
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    if (now) {
      unseen(w, 'memory::save', { bank: SITE, text: OLD })
      expect(find(w, SITE, 's7').created_at).not.toBe(find(w, SHOP, 's7').created_at)
    }
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(200)
    expect(read(host, 'pane-where')).toEqual(['acme/shop · releases'])
    expect(read(host, 'meanwhile')).toEqual(['IT LEFT HERE WHILE YOU WROTE', STAY])
    expect(read(host, 'pane-meta')).toEqual(['It left here just now. The same words are told in acme/site.'])
    expect(marked()).toEqual([])
    expect((host.items('table') as { key: string }[]).map((x) => x.key)).toContain(SITE7)
  })

  it('moved here, told again where it was, and then forgotten elsewhere: they stay with it', async () => {
    const w = world()
    await wide(w)
    await begin()
    await moveTo('acme/site')
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
    await theirs(w, 'memory::delete', { bank: SITE, id: 's7' })
    expect(read(host, 'pane-where')).toEqual(['acme/site · releases'])
    expect(read(host, 'meanwhile')).toEqual(['IT LEFT HERE WHILE YOU WROTE', STAY])
    expect([host.prop('draft', 'value'), marked()]).toEqual([WORDS, []])
  })

  it('among the newest 3000 of a bank no more, it is still told, and still has them', async () => {
    const w = world()
    const shelf = (i: number) => {
      const at = NOW - i * 60_000
      return memoryOf(`l${i}`, `Shelf ${i} is counted on Mondays.`, { stated_at: at, updated_at: at })
    }
    w.records[SHOP] = Array.from({ length: 3000 }, (_, i) => shelf(i))
    await wide(w)
    await host.type('wide-find', 'Shelf 2999 is')
    await host.tick(500)
    await begin(`${SHOP}/l2999`, 'Shelf 2999 is counted on Fridays.')
    const count = Number(read(host, 'show:all')[1])
    unseen(w, 'memory::save', { bank: SHOP, text: 'Shelf 3000 is new.' })
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(500)
    expect(marked()).toEqual([`${SHOP}/l2999`])
    // Read by itself: it is counted once.
    expect(read(host, 'show:all')).toEqual(['Everything', String(count + 1)])
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('save')
    expect(wrote()).toEqual([['l2999', 'Shelf 2999 is counted on Fridays.']])
  })

  it.each([
    ['moved', 'acme/site', {}],
    ['moved, and taken back', 'acme/shop', undoing],
  ])('%s, the pane is never of one that left', async (_, where, ui) => {
    host = await app(world(), { ui, env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
    await host.mount('root')
    await host.select('table', S7)
    // The same controls all along: a finger or a keyboard on them stays there.
    const how = host.find('told').id
    await moveTo('acme/site')
    expect(called(host, 'memory::restore')).toHaveLength(ui === undoing ? 1 : 0)
    expect(read(host, 'pane-where')).toEqual([`${where} · releases`])
    expect(host.find('told').id).toBe(how)
  })

  it('saved and taken back, what was typed on meanwhile goes back with it', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    host = await app(w, { ui: undoing, env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
    await host.mount('root')
    await begin()
    const editor = field()
    await host.press('save')
    const more = 'Releases leave on Thursdays, before 16:00.'
    await host.type('draft', more)
    open()
    await host.tick(200)
    expect(read(host, 'pane-text')).toEqual([OLD])
    expect([field(), host.prop('draft', 'value'), marked()]).toEqual([editor, more, [S7]])
  })

  it('its page goes with it, and says what it says now', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', WORDS)
    const editor = field()
    await reworded(w)
    expect(field()).toBe(editor)
    expect(read(host, 'meanwhile').slice(0, 2)).toEqual(['IT CHANGED WHILE YOU WROTE', MONDAYS])
    await host.tick(700)
    await host.press('leave')
    expect(read(host, 'words')).toEqual([MONDAYS])
    // What somebody else did is read before it is answered.
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    await host.press('got')
    expect(shown(host, 'right')).toBe(true)
  })

  it('its page, forgotten or replaced elsewhere: the words, and a way on', async () => {
    const w = world()
    const first = await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', WORDS)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'left')[0]).toBe('Forgotten just now')
    expect(host.prop('save', 'visible')).toBe(false)
    await host.press('bring-back')
    await host.tick(700)
    expect([host.prop('draft', 'value'), shown(host, 'left')]).toEqual([WORDS, false])
    await theirs(w, 'memory::supersede', {
      bank: SHOP,
      id: 's7',
      superseded_by: 's6',
      expected_memory: { revision: find(w, SHOP, 's7').revision },
      expected_superseded_by: { revision: find(w, SHOP, 's6').revision },
    })
    expect(host.prop('into', 'title')).toBe('Release 2.4 waits for #482.')
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.unmount(first)
    // Find says where they are.
    await host.mount('find', { view: 'gone' } as never)
    await host.tick(700)
    expect(read(host, `gone:${S7}`)[1]).toMatch(/^acme\/shop · not saved · replaced /)
  })

  it.each([
    ['find', 'the answer comes first', false],
    ['find', 'the event comes first', true],
    ['root', 'the answer comes first', false],
    ['root', 'the event comes first', true],
  ])('in a list (%s), its row and its field stay the same ones as it is saved, when %s', async (name, _, tells) => {
    let answer = gate()
    const w = world({ tells, wait: (fn) => (fn === 'memory::correct' ? answer.hold : undefined) })
    await page(name, w)
    if (name === 'root') await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    const editor = field()
    await host.press('save')
    // Told by its event before it is answered, that is not somebody else's.
    await host.tick(200)
    expect(shown(host, 'meanwhile')).toBe(false)
    const more = 'Releases leave on Thursdays, before 16:00.'
    await host.type('draft', more)
    answer.open()
    await host.tick(200)
    expect([field(), host.prop('draft', 'value')]).toEqual([editor, more])
    expect(shown(host, `row:${NEW1}`)).toBe(true)
    expect(shown(host, `row:${S7}`)).toBe(false)
    // And once more.
    answer = gate()
    await host.press('save')
    await host.tick(200)
    const last = 'Releases leave on Thursdays, before 15:00.'
    await host.type('draft', last)
    answer.open()
    await host.tick(200)
    expect([field(), host.prop('draft', 'value')]).toEqual([editor, last])
    // By somebody else too.
    await reworded(w, 'new2')
    expect([field(), host.prop('draft', 'value')]).toEqual([editor, last])
    expect(shown(host, 'meanwhile')).toBe(true)
    // Told again as they were, the ones before have rows of their own.
    for (const [id, text] of [
      ['new2', more],
      ['new1', WORDS],
      ['s7', OLD],
    ]) {
      const revision = Number(find(w, SHOP, id).revision)
      await theirs(w, 'memory::restore', { memories: [{ bank: SHOP, id, revision, to: revision - 1 }] })
      expect(read(host, `row:${SHOP}/${id}`)[0]).toBe(text)
      expect(read(host, `row:${SHOP}/new3`)[0]).toBe(MONDAYS)
      expect(host.prop('draft', 'value')).toBe(last)
    }
  })

  it('saved, the one after it is still the one after it', async () => {
    await wide()
    await host.select('table', S7)
    const keys = (host.items('table') as { key: string }[]).map((r) => r.key)
    const next = keys[keys.indexOf(S7) + 1]
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press('save')
    await host.tick(700)
    await host.press(`right:${NEW1}`)
    await host.tick(10)
    expect(host.prop('table', 'selected')).toBe(next)
  })
})

describe('what a tap or a key does while words are begun', () => {
  it('no key answers for a memory they are begun for', async () => {
    await wide()
    await begin()
    await host.select('table', S6)
    await host.select('table', S7)
    await host.tick(1000)
    for (const key of ['y', 'delete']) await host.shortcut(key)
    await host.tick(200)
    expect(called(host, 'memory::update').length + called(host, 'memory::delete').length).toBe(0)
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('from one with words to another with words, each has a field of its own', async () => {
    await wide()
    await begin()
    await begin(S6, 'Release 2.4 is out.')
    const editor = host.find('draft').id
    await host.select('table', S7)
    expect(host.find('draft').id).not.toBe(editor)
  })

  it('a second Save waits for the first, wherever the person was meanwhile', async () => {
    const { hold, open } = gate()
    await wide(world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) }))
    await begin()
    await host.press('save')
    await host.select('table', S6)
    await host.select('table', S7)
    expect(host.prop('save', 'enabled')).toBe(false)
    open()
    await host.tick(200)
    expect(wrote()).toEqual([['s7', WORDS]])
    expect(shown(host, 'draft')).toBe(false)
    expect(host.toasts.map((t) => (t as Json).text)).toEqual(['Saved. New chats get the new words.'])
  })

  it('a Save that fails leaves them, to be saved again', async () => {
    const w = world({ broken: { 'memory::correct': new HostError('invocation_failed', 'the disk is full') } })
    await wide(w)
    await begin()
    await host.press('save')
    await host.tick(200)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    w.broken = {}
    await host.press('save')
    expect(wrote().at(-1)).toEqual(['s7', WORDS])
    await host.tick(10)
    expect(shown(host, 'draft')).toBe(false)
  })

  it('left during a Save and begun again, it has the words that were saved', async () => {
    const { hold, open } = gate()
    await wide(world({ tells: false, wait: (fn) => (fn === 'memory::correct' ? hold : undefined) }))
    await begin()
    await host.press('save')
    await host.press('leave')
    await host.press(`change:${S7}`)
    open()
    await host.tick(200)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(shown(host, 'meanwhile')).toBe(false)
  })

  it('over the keyboard there is only its editor: the way to Ask is back with the words saved, or left', async () => {
    host = await app(world(), { env: { windowClass: 'compact', width: 390, height: 844 } } as never)
    await host.mount('root')
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    const ask = () => read(host).includes('What will it be told if I ask…')
    expect(ask()).toBe(true)
    for (const by of ['leave', 'save']) {
      await host.press(`change:${S7}`)
      await host.type('draft', WORDS)
      expect(ask()).toBe(false)
      await host.press(by)
      await host.tick(200)
      expect(ask()).toBe(true)
    }
  })

  it('a page over a list with an open editor leaves the keyboard alone', async () => {
    host = await app(world(), { env: { windowClass: 'compact', width: 390, height: 844 } } as never)
    await host.mount('find')
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.mount('memory', { bank: SHOP, id: 's7' } as never)
    await host.tick(10)
    expect(host.findAll('draft').map((n) => n.props?.autofocus === true)).toEqual([true, false])
  })

  it('the only memory there was, forgotten by somebody else: they are still there', async () => {
    const w = world({ rules: {} })
    for (const bank of Object.keys(w.records)) w.records[bank] = w.records[bank].filter((m) => m.id === 's7')
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('leave')
    expect(shown(host, 'pane')).toBe(false)
  })

  it('what runs out says that letting it go drops words', async () => {
    host = await app(world())
    const first = await host.mount('memory', { bank: SHOP, id: 's8' } as never)
    await host.tick(10)
    await host.press('change')
    await host.type('draft', '#471 was reviewed by Mira.')
    await host.unmount(first)
    await host.mount('ending')
    await host.tick(700)
    expect(read(host, 'unsaved')).toEqual(['You began other words for it, and they are not saved.'])
  })

  it('a long table marks a row that comes later', async () => {
    const w = world()
    w.records[SHOP] = Array.from({ length: 400 }, (_, i) =>
      memoryOf(`l${i}`, `Shelf ${i} is counted on Mondays.`, {
        stated_at: NOW - i * 60_000,
        updated_at: NOW - i * 60_000,
      }),
    )
    await wide(w)
    const far = `${SHOP}/l390`
    await host.type('wide-find', 'Shelf 390 is')
    await host.tick(500)
    await begin(far, 'Shelf 390 is counted on Fridays.')
    await host.type('wide-find', '')
    await host.tick(500)
    for (let i = 0; i < 6 && !cells(far); i++) {
      await host.emit('table', 'endReached')
      await host.tick(200)
    }
    expect(cells(far)?.[3]).toBe('not saved')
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
    const told = host.prop('told', 'parts')
    await host.unmount(first)
    // From another place.
    const second = await sheet({ bank: YOU })
    expect(host.prop('text', 'value')).toBe('The office is closed on Monday.')
    expect(host.prop('told', 'parts')).toEqual(told)
    await host.press('remember')
    expect(called(host, 'memory::save')).toMatchObject([
      { text: 'The office is closed on Monday.', tags: ['transient'], bank: 'site-d4e5f6' },
    ])
    await host.unmount(second)
    await sheet()
    expect(host.prop('text', 'value')).toBe('')
  })

  it.each([
    ['one', { bank: SHOP }, {}, 'shop-a1b2c3'],
    ['none', {}, { bank: SHOP }, 'main'],
  ])('are told where the sheet said, opened from %s place, whoever opens it next', async (_, from, next, bank) => {
    host = await app(world())
    const first = await sheet(from)
    await host.type('text', 'The office is closed on Monday.')
    const told = host.prop('told', 'parts')
    await host.unmount(first)
    await sheet(next)
    expect(host.prop('told', 'parts')).toEqual(told)
    await host.press('remember')
    expect(called(host, 'memory::save')).toMatchObject([{ text: 'The office is closed on Monday.', bank }])
  })

  it('typed on while they are being remembered: that is the next one’s', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    const more = 'The office is closed on Monday. So is the shop.'
    await host.type('text', more)
    open()
    await host.tick(200)
    expect(shown(host, 'text')).toBe(false)
    await host.press('another')
    expect(host.prop('text', 'value')).toBe(more)
    // And when the sheet is closed on what was remembered.
    await host.press('remember')
    await host.tick(200)
    await host.unmount(first)
    await sheet({ bank: SHOP })
    expect(host.prop('text', 'value')).toBe('')
  })

  it('typed on, and closed on what was remembered: they are there the next time', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.type('text', 'The office is closed on Monday. So is the shop.')
    open()
    await host.tick(200)
    await host.press('done')
    await host.unmount(first)
    await sheet({})
    expect(host.prop('text', 'value')).toBe('The office is closed on Monday. So is the shop.')
  })

  it('opened again before they are remembered, they are not remembered twice', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.unmount(first)
    await sheet({ bank: SHOP })
    expect(host.prop('remember', 'enabled')).toBe(false)
    open()
    await host.tick(200)
    expect(shown(host, 'another')).toBe(true)
    expect(called(host, 'memory::save')).toHaveLength(1)
    await host.press('another')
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

  it('typed while the last ones are being remembered, with the one they take the place of', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.select('keep', 1)
    open()
    await host.tick(200)
    await host.press('another')
    await host.tick(700)
    expect([host.prop('text', 'value'), host.prop('keep', 'selected')]).toEqual([
      'Mira owns billing now. Ask her about invoices.',
      1,
    ])
    await host.press('remember')
    expect(called(host, 'memory::supersede')).toMatchObject([{ id: 's5' }])
  })

  it('and what the last ones took the place of is not asked again', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    await sheet({ bank: SHOP })
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.select('keep', 1)
    await host.press('remember')
    await host.type('text', 'Mira owns billing now. Ask her about all invoices.')
    open()
    await host.tick(200)
    await host.press('another')
    await host.tick(700)
    expect(called(host, 'memory::supersede')).toMatchObject([{ id: 's5' }])
    expect(host.prop('text', 'value')).toBe('Mira owns billing now. Ask her about all invoices.')
    expect(host.findAll('keep').map((n) => n.props?.selected)).not.toContain(1)
    expect(read(host).filter((text) => /Choose again|not told any more/.test(text))).toEqual([])
  })

  it.each([
    ['the old one is told still: it is chosen', true],
    ['the old one is not told any more: it is said, and asked again', false],
  ])('chosen again for the next words, before the last ones have its place, and %s', async (_, stays) => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) })
    if (stays) w.broken['memory::supersede'] = new HostError('invocation_failed', 'the disk is full')
    host = await app(w)
    await sheet({ bank: SHOP })
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.select('keep', 1)
    await host.press('remember')
    await host.type('text', 'Mira owns billing now. Ask her about all invoices.')
    await host.tick(700)
    await host.select('keep', 0)
    await host.select('keep', 1)
    open()
    await host.tick(200)
    await host.press('another')
    await host.tick(700)
    expect(host.prop('text', 'value')).toBe('Mira owns billing now. Ask her about all invoices.')
    if (stays) expect(host.prop('keep', 'selected')).toBe(1)
    else expect(read(host, 'knows')).toContain('The one you chose is not told any more. This is another.')
  })

  it('the very same words for another place, while the first are being remembered: they are other ones', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.type('text', '')
    await host.unmount(first)
    await sheet({ bank: SITE })
    await host.press('idea:0')
    await host.type('text', 'The office is closed on Monday.')
    open()
    await host.tick(200)
    await host.press('another')
    expect(host.prop('text', 'value')).toBe('The office is closed on Monday.')
    await host.press('remember')
    expect(called(host, 'memory::save').map((c) => [c.bank, c.text])).toEqual([
      [SHOP, 'The office is closed on Monday.'],
      [SITE, 'The office is closed on Monday.'],
    ])
  })

  const tells = async (what: string, how: string) => {
    await host.select('told', what)
    await host.press(`pick:${how}`)
  }
  it.each([
    ['when', 'In every chat', { bank: SHOP, pinned: true }],
    ['where', 'acme/site', { bank: SITE, pinned: false }],
    ['end', 'A week from now', { bank: SHOP, tags: ['transient'] }],
  ])('told otherwise (%s) once they were sent, they are there to be sent again', async (what, how, told) => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await tells(what, how)
    open()
    await host.tick(200)
    await host.press('another')
    expect(host.prop('text', 'value')).toBe('The office is closed on Monday.')
    // For another place, or as it is not told yet.
    if (what === 'where') {
      await host.press('remember')
      expect(called(host, 'memory::save').at(-1)).toMatchObject(told)
    } else
      expect(JSON.stringify(host.prop('told', 'parts'))).toContain(what === 'when' ? 'in\u00a0every' : 'Friday\u00a025')
  })

  it('chosen to take the place of one once they were sent, they are there still', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    await sheet({ bank: SHOP })
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.press('remember')
    await host.select('keep', 1)
    open()
    await host.tick(200)
    await host.press('another')
    expect(host.prop('text', 'value')).toBe('Mira owns billing now. Ask her about invoices.')
  })

  it('a space after them is nothing typed: the next one begins with none', async () => {
    const { hold, open } = gate()
    host = await app(world({ wait: (fn) => (fn === 'memory::save' ? hold : undefined) }))
    await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    await host.type('text', 'The office is closed on Monday. ')
    open()
    await host.tick(200)
    await host.press('another')
    expect(host.prop('text', 'value')).toBe('')
  })

  it('how they are to be told goes with them: the next ones are told as any other', async () => {
    host = await app(world())
    const pinned = () => called(host, 'memory::save').map((c) => [c.pinned, c.tags])
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await tells('when', 'In every chat')
    await host.press('remember')
    await host.press('another')
    await host.type('text', 'The shop is closed on Tuesday.')
    await tells('end', 'A week from now')
    await host.press('remember')
    await host.press('another')
    await host.type('text', 'The bar is closed on Thursday.')
    await host.press('remember')
    expect(pinned()).toEqual([
      [true, []],
      [false, ['transient']],
      [false, []],
    ])
    // Chosen for no words, and closed.
    await host.press('another')
    await host.type('text', 'The gym is closed on Sunday.')
    await tells('when', 'In every chat')
    await host.type('text', '')
    await host.unmount(first)
    const second = await sheet({ bank: SHOP })
    await host.type('text', 'The gym is closed on Friday.')
    await tells('end', 'A week from now')
    await host.type('text', '')
    await host.unmount(second)
    await sheet({ bank: SHOP })
    await host.type('text', 'The gym is closed on Saturday.')
    await host.press('remember')
    expect(pinned().slice(3)).toEqual([[false, []]])
  })

  it.each([
    ['Undo', 'memory::restore', 'undo'],
    ['“Replace it now”', 'memory::supersede', 'replace'],
  ])('%s of a sheet that is closed says nothing of the next one', async (_, fn, tag) => {
    let hold: Promise<unknown> | undefined
    const w = world({ wait: (called) => (called === fn ? hold : undefined) })
    // The one it was to take the place of is told still.
    w.broken['memory::supersede'] = new HostError('invocation_failed', 'the disk is full')
    host = await app(w)
    const first = await sheet({ bank: SHOP })
    await host.type('text', 'Mira owns billing now. Ask her about invoices.')
    await host.tick(700)
    await host.select('keep', 1)
    await host.press('remember')
    await host.tick(700)
    w.broken = {}
    const answer = gate()
    hold = answer.hold
    const asked = called(host, fn).length
    await host.press(tag)
    await host.unmount(first)
    await sheet({ bank: SHOP })
    await host.type('text', 'The office is closed on Monday.')
    await host.press('remember')
    const said = read(host, 'saved')
    expect(said).toContain('The office is closed on Monday.')
    answer.open()
    await host.tick(200)
    expect(called(host, fn)).toHaveLength(asked + 1)
    expect(read(host, 'saved')).toEqual(said)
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
