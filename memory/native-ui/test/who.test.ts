/**
 * Which memory a key is of. The worker makes it of the words, so the same sentence told again has the key another
 * memory had: a row, a page and words begun are of the one they were for, wherever that goes.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, NOW, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, elsewhere, find, gate, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const OLD = 'Releases leave on Fridays, before 16:00.'
const WORDS = 'Releases leave on Thursdays.'
const OTHER = 'Release 2.4 is out.'
const S7 = `${SHOP}/s7`
const S6 = `${SHOP}/s6`
const SITE7 = `${SITE}/s7`

async function wide(w: World = world(), ui = {}) {
  host = await app(w, { ui, env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
  await host.mount('root')
  await host.tick(10)
}
async function phone(name: string, w: World = world(), params: Json = {}) {
  host = await app(w, { env: { windowClass: 'compact', width: 390, height: 844 } } as never)
  const at = await host.mount(name, params as never)
  await host.tick(10)
  return at
}
const begin = async (key = S7, words = WORDS) => {
  await host.select('table', key)
  await host.press(`change:${key}`)
  await host.type('draft', words)
}
const rows = () => host.items('table') as { key: string; cells: unknown[] }[]
const marked = () => rows().flatMap((r) => (r.cells.includes('not saved') ? [r.key] : []))
const theirs = async (w: World, fn: string, payload: Json) => {
  const answer = await elsewhere(host, w, fn, payload)
  await host.tick(160)
  return answer
}
/** Somebody else writes, and nothing tells it. */
const unseen = (w: World, fn: string, payload: Json) => {
  host.clock += 1000
  return answersOf(w)[fn](payload, host)
}
/** The same before there is an app. */
const unseenIn = (w: World, fn: string, payload: Json) => answersOf(w)[fn](payload, { clock: NOW - 1000 } as never)
/** Read again whole, as after an outage. */
const back = async () => {
  await host.env({ online: false })
  await host.env({ online: true })
  await host.tick(200)
}
const at = (w: World, bank: string, id: string): Json => ({
  bank,
  id,
  expected_memory: { revision: find(w, bank, id).revision },
})
const reword = (w: World, id: string, text: string, bank = SHOP): Json => ({
  ...at(w, bank, id),
  text,
  reason: 'reworded by the person',
  keep_count: true,
})
const moving = (w: World, from: string, to: string, id = 's7'): Json => {
  const { bank: _, ...one } = at(w, from, id)
  return { ...one, from, to }
}
const wrote = () => called(host, 'memory::correct').map((c) => [c.bank, c.id, c.text])
/** What comes after `of` in the tags inside a node: the keys of its rows. */
const tags = (inside: string, of: string): string[] => {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']>) => {
    const tag = node.props?.testTag
    if (typeof tag === 'string' && tag.startsWith(of)) out.push(tag.slice(of.length))
    for (const all of Object.values(node.slots ?? {})) for (const child of all) walk(child)
  }
  walk(host.find(inside))
  return out
}
/** What the rows of a list on the phone say, by their key. */
const listed = (list: string): [string, string][] =>
  tags(list, 'row:')
    .map((key): [string, string] => [key, read(host, `row:${key}`)[0]])
    .sort()
const told = (w: World, ...banks: string[]): [string, string][] =>
  banks
    .flatMap((bank) =>
      w.records[bank].flatMap((m): [string, string][] =>
        m.invalid_at === undefined ? [[`${bank}/${m.id}`, String(m.text)]] : [],
      ),
    )
    .sort()

describe('a key that is another memory’s now', () => {
  const REPLACED = ['IT WAS REPLACED WHILE YOU WROTE', OLD, 'Keep mine', 'Take these']
  /** Words begun for s7, which somebody forgets; then another memory comes to say what it said. */
  const ways: [string, (w: World) => Promise<unknown>][] = [
    [
      'reworded here',
      async () => {
        await begin(S6, OLD)
        await host.press('save')
        await host.tick(700)
      },
    ],
    ['reworded elsewhere', (w) => theirs(w, 'memory::correct', reword(w, 's6', OLD))],
    [
      'reworded elsewhere while the app was away',
      async (w) => {
        unseen(w, 'memory::correct', reword(w, 's6', OLD))
        await back()
      },
    ],
    [
      'moved in from another place',
      async (w) => {
        await theirs(w, 'memory::save', { bank: SITE, text: OLD })
        await theirs(w, 'memory::move', moving(w, SITE, SHOP))
      },
    ],
  ]

  it.each(ways)('%s: that one has no words begun, and these are where it is told of', async (_, comes) => {
    const w = world()
    await wide(w)
    const first = find(w, SHOP, 's7').created_at
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await comes(w)
    expect(find(w, SHOP, 's7')).toMatchObject({ text: OLD })
    expect(find(w, SHOP, 's7').created_at).not.toBe(first)
    await host.select('table', S7)
    expect(read(host, 'pane-text')).toEqual([OLD])
    expect([shown(host, 'draft'), marked()]).toEqual([false, []])
    // Under "Gone", in a row that is not the other one's.
    await host.press('show:gone')
    await host.tick(200)
    const [key, ...more] = marked()
    expect(more).toEqual([])
    expect(key).not.toBe(S7)
    await host.select('table', key)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(read(host, 'meanwhile')).toEqual(REPLACED)
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(host.prop('pane-back', 'visible')).toBe(false)
    expect(wrote().filter(([, , text]) => text === WORDS)).toEqual([])
    // Only the person says that they are for that one.
    await host.tick(700)
    await host.press('mine')
    expect(shown(host, 'meanwhile')).toBe(false)
    expect(host.prop('save', 'enabled')).not.toBe(false)
    await host.press('save')
    expect(wrote().at(-1)).toEqual([SHOP, 's7', WORDS])
    await host.press('show:all')
    expect([marked(), shown(host, 'draft')]).toEqual([[], false])
  })

  it('all of it while the app was away: they are not ready to be saved over that one', async () => {
    const w = world()
    await wide(w)
    await begin()
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    unseen(w, 'memory::correct', reword(w, 's6', OLD))
    await back()
    expect([host.prop('draft', 'value'), read(host, 'meanwhile')]).toEqual([WORDS, REPLACED])
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.select('table', S7)
    expect([read(host, 'pane-text'), shown(host, 'draft')]).toEqual([[OLD], false])
  })

  it('and that one forgotten too, before “Gone” is read there: each has its row, and its words', async () => {
    const w = world()
    const { id } = w.records[SITE][0]
    unseenIn(w, 'memory::save', { bank: SITE, text: OLD })
    await phone('find', w)
    await host.press(`text:${SITE7}`)
    await host.press(`change:${SITE7}`)
    await host.type('draft', WORDS)
    await theirs(w, 'memory::delete', { bank: SITE, id: 's7' })
    // No event of these came yet.
    unseen(w, 'memory::correct', reword(w, String(id), OLD, SITE))
    unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
    await host.press('view:gone')
    await host.tick(700)
    const said = (key: string) => read(host, `gone:${key}`)[1]
    const [key, ...more] = tags('found', 'gone:').filter((key) => said(key).includes('not saved'))
    expect(more).toEqual([])
    expect(key).not.toBe(SITE7)
    expect(said(SITE7)).toMatch(/^acme\/site · forgotten /)
    const [bank, at] = key.split('/')
    await host.mount('memory', { bank, id: at } as never)
    await host.tick(700)
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('“Take these” is of the one that took its place, too', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await ways[1][1](w)
    // What is picked is the one that was: its words are there, and what was said of it since.
    expect(read(host, 'meanwhile')).toEqual(REPLACED)
    expect(read(host, 'pane-meta')).toEqual(['Another memory says the same now.'])
    await host.tick(700)
    await host.press('theirs')
    expect(host.prop('table', 'selected')).toBe(S7)
    // Nothing is changed then: there is nothing open.
    expect([read(host, 'pane-text'), shown(host, 'draft')]).toEqual([[OLD], false])
    await host.press('show:gone')
    expect(marked()).toEqual([])
  })

  it('with words of its own, nothing goes over them', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await begin(S6, OTHER)
    await ways[1][1](w)
    expect([host.prop('draft', 'value'), marked()]).toEqual([OTHER, [S7]])
    await host.press('show:gone')
    await host.tick(200)
    await host.select('table', marked()[0])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(read(host, 'meanwhile')).toEqual([REPLACED[0], 'Your words stay here, to read and copy.'])
  })

  it('taken back, the key is its own again, and so are the words', async () => {
    const w = world()
    let toasts = 0
    await wide(w, { toast: () => toasts++ === 0 })
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await begin(S6, OLD)
    const more = 'Releases leave on Sundays.'
    await host.press('save')
    await host.tick(700)
    expect(called(host, 'memory::restore')).toHaveLength(1)
    expect(read(host, 'pane-text')).toEqual(['Release 2.4 waits for #482.'])
    await host.press('show:gone')
    await host.tick(200)
    expect(marked()).toEqual([S7])
    await host.select('table', S7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.type('draft', more)
    await host.press('pane-back')
    await host.tick(700)
    await host.press('save')
    expect(wrote().at(-1)).toEqual([SHOP, 's7', more])
  })

  it('taken back elsewhere, each has its key and its words again', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await begin(S6, OLD)
    await host.press('save')
    await host.tick(200)
    await host.press(`change:${S7}`)
    await host.type('draft', OTHER)
    const [s6, s7] = [find(w, SHOP, 's6'), find(w, SHOP, 's7')]
    await theirs(w, 'memory::restore', {
      memories: [s7, s6].map((m) => ({ bank: SHOP, id: m.id, revision: m.revision, to: Number(m.revision) - 1 })),
    })
    expect(marked()).toEqual([S6])
    expect([read(host, 'pane-text'), host.prop('draft', 'value')]).toEqual([['Release 2.4 waits for #482.'], OTHER])
    await host.press('show:gone')
    await host.tick(200)
    expect(marked()).toEqual([S7])
  })

  it('on the phone: Find says where they are, and its page has them', async () => {
    const w = world()
    const first = await phone('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', WORDS)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::correct', reword(w, 's6', OLD))
    expect(read(host, 'left')).toEqual(['Another memory says the same now', 'Chats are told that one.'])
    expect(host.prop('into', 'title')).toBe(OLD)
    await host.unmount(first)
    const list = await host.mount('find', { view: 'gone' } as never)
    await host.tick(700)
    const gone = tags('found', 'gone:').filter((key) => read(host, `gone:${key}`)[1].includes('not saved'))
    expect(gone.map((key) => read(host, `gone:${key}`).slice(0, 2))).toEqual([
      [OLD, 'acme/shop · not saved · another memory says the same now'],
    ])
    const [bank, id] = gone[0].split('/')
    await host.unmount(list)
    await host.mount('memory', { bank, id } as never)
    await host.tick(700)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(called(host, 'memory::get')).toEqual([])
    await host.press('mine')
    await host.press('save')
    expect(wrote()).toEqual([[SHOP, 's7', WORDS]])
  })
})

describe('a memory moved here, and its sentence told again where it was', () => {
  const again = async (w: World) => {
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(200)
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
  }

  it.each(['root', 'find'])('in a list (%s), each has a row, and the words are saved over its own', async (list) => {
    const w = world()
    const first = await phone('memory', w, { bank: SHOP, id: 's7' })
    await host.mount(list, { bank: SHOP } as never)
    await host.tick(100)
    if (list === 'root') await host.press(`place:${SHOP}`)
    await again(w)
    await host.unmount(first)
    const inside = list === 'root' ? 'book' : 'found'
    expect(listed(inside)).toEqual(told(w, SHOP))
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press('save')
    await host.tick(700)
    expect(wrote()).toEqual([[SHOP, 's7', WORDS]])
    expect(listed(inside)).toEqual(told(w, SHOP))
    expect(listed(inside).map(([, text]) => text)).toContain(WORDS)
  })

  it('moved back elsewhere, changed and saved, it is in its row with the new words', async () => {
    const w = world()
    await phone('memory', w, { bank: SHOP, id: 's7' })
    await host.mount('find', { bank: SHOP } as never)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(200)
    await theirs(w, 'memory::move', moving(w, SITE, SHOP))
    expect(listed('found')).toEqual(told(w, SHOP))
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press('save')
    await host.tick(700)
    expect(listed('found')).toEqual(told(w, SHOP))
  })

  it('words begun for the one that was moved are saved over that one', async () => {
    const w = world()
    await wide(w)
    await host.select('table', S7)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(200)
    await begin(SITE7)
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
    const stays = () => [host.prop('table', 'selected'), host.prop('draft', 'value'), marked()]
    expect(stays()).toEqual([SITE7, WORDS, [SITE7]])
    await back()
    expect(stays()).toEqual([SITE7, WORDS, [SITE7]])
    await host.press('save')
    await host.tick(200)
    expect(wrote()).toEqual([[SITE, 's7', WORDS]])
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
  })

  it('and forgotten there, words begun for that one stay with it, and it is under “Gone”', async () => {
    const w = world()
    await wide(w)
    await host.select('table', S7)
    await again(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'pane-where')).toEqual(['acme/shop · releases'])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    expect(marked()).toEqual([])
    await host.press('show:gone')
    await host.tick(200)
    expect(marked()).toEqual([S7])
    // The one that went to the other place is told, and not the one that was forgotten.
    await host.press('show:all')
    await host.select('table', SITE7)
    expect([read(host, 'pane-text'), shown(host, 'draft')]).toEqual([[OLD], false])
  })

  it('while it is told in the other place only, it is not among the forgotten', async () => {
    await wide()
    await host.select('table', S7)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(200)
    await host.press('show:gone')
    await host.tick(200)
    expect(rows().map((r) => r.key)).not.toContain(S7)
  })
})

describe('moved elsewhere, and written again there before that was read', () => {
  const writes: [string, (w: World) => void, string, string][] = [
    ['pinned', (w) => unseen(w, 'memory::update', { ...at(w, SITE, 's7'), pinned: true }), SITE7, OLD],
    ['said again', (w) => unseen(w, 'memory::save', { bank: SITE, text: OLD }), SITE7, OLD],
    ['reworded', (w) => unseen(w, 'memory::correct', reword(w, 's7', OTHER, SITE)), `${SITE}/new1`, OTHER],
    ['moved on', (w) => unseen(w, 'memory::move', moving(w, SITE, YOU)), `${YOU}/s7`, OLD],
    [
      'moved on, and pinned there',
      (w) => {
        unseen(w, 'memory::move', moving(w, SITE, YOU))
        unseen(w, 'memory::update', { ...at(w, YOU, 's7'), pinned: true })
      },
      `${YOU}/s7`,
      OLD,
    ],
    [
      'reworded and moved on',
      (w) => {
        unseen(w, 'memory::correct', reword(w, 's7', OTHER, SITE))
        unseen(w, 'memory::move', moving(w, SITE, YOU, 'new1'))
      },
      `${YOU}/new1`,
      OTHER,
    ],
  ]
  const byEvent = async (bank: string) => {
    await host.emitObserved('memory::on-item-changed', { event_type: 'deleted', bank, memory: { id: 's7' } } as never)
    await host.tick(200)
  }

  it.each(
    writes.flatMap(([what, write, key, text]) =>
      ['an event of the place it left', 'an outage'].map((after) => ({ what, after, write, key, text })),
    ),
  )('$what, and read after $after: the words are with it', async ({ after, write, key, text }) => {
    const w = world()
    await wide(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    write(w)
    await (after === 'an outage' ? back() : byEvent(SHOP))
    expect(marked()).toEqual([key])
    expect(host.prop('table', 'selected')).toBe(key)
    expect([read(host, 'pane-text'), host.prop('draft', 'value')]).toEqual([[text], WORDS])
    expect(shown(host, 'meanwhile')).toBe(text !== OLD)
    await back()
    expect(marked()).toEqual([key])
    expect(rows().filter((r) => r.key === key)).toHaveLength(1)
  })

  it('an older worker, that answers a page and not the ones asked for, is understood', async () => {
    const w = world()
    host = await app(w, {
      env: { windowClass: 'wide', width: 1368, height: 900 },
      calls: {
        'memory::list': ({ ids: _, ...p }: Json, h: TestHost) => {
          const { live: __, ...answer } = answersOf(w)['memory::list']({ ...p, limit: 500 }, h) as Json
          return JSON.parse(JSON.stringify(answer))
        },
      },
    } as never)
    await host.mount('root')
    await host.tick(10)
    const count = rows().length
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    unseen(w, 'memory::update', { ...at(w, SITE, 's7'), pinned: true })
    await back()
    expect([marked(), rows().length]).toEqual([[SITE7], count])
    expect(new Set(rows().map((r) => r.key)).size).toBe(count)
  })

  it('moved, taken back, and moved and taken back again: they are with it', async () => {
    const w = world()
    await wide(w)
    await begin()
    for (let i = 0; i < 2; i++) {
      await theirs(w, 'memory::move', moving(w, SHOP, SITE))
      const [here, there] = [Number(find(w, SHOP, 's7').revision), Number(find(w, SITE, 's7').revision)]
      const was = { bank: SITE, id: 's7', revision: there, ...(there ? { to: there - 1 } : {}) }
      unseen(w, 'memory::restore', { memories: [{ bank: SHOP, id: 's7', revision: here, to: here - 1 }, was] })
    }
    await back()
    expect([marked(), host.prop('draft', 'value')]).toEqual([[S7], WORDS])
  })

  it('come back from one place, and gone to another', async () => {
    const w = world()
    await wide(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, YOU))
    unseen(w, 'memory::move', moving(w, YOU, SITE))
    unseen(w, 'memory::restore', {
      memories: [
        { bank: YOU, id: 's7', revision: 1, to: 0 },
        { bank: SITE, id: 's7', revision: 0 },
      ],
    })
    await back()
    expect(marked()).toEqual([`${YOU}/s7`])
  })

  it('taken back, once it was seen here only as it was then', async () => {
    const w = world()
    // Reworded before the app opens, and its new words are what it shows.
    const { id } = (unseenIn(w, 'memory::correct', reword(w, 's7', OTHER)) as { memory: Json }).memory
    await wide(w)
    await begin(`${SHOP}/${id}`)
    unseen(w, 'memory::restore', {
      memories: [
        { bank: SHOP, id, revision: 0 },
        { bank: SHOP, id: 's7', revision: find(w, SHOP, 's7').revision, to: Number(find(w, SHOP, 's7').revision) - 1 },
      ],
    })
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await back()
    expect([marked(), host.prop('draft', 'value')]).toEqual([[SITE7], WORDS])
  })

  it('told in two other places since, nobody can say which is it: they stay, and that is said', async () => {
    const w = world()
    await wide(w)
    // It was told in both once, and is one of the two again.
    await theirs(w, 'memory::move', moving(w, SHOP, YOU))
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    for (const bank of [SITE, YOU]) unseen(w, 'memory::update', { ...at(w, bank, 's7'), pinned: true })
    await back()
    expect(marked()).toEqual([])
    expect(read(host, 'pane-where')).toEqual(['acme/shop · releases'])
    expect(read(host, 'meanwhile')).toEqual(['IT LEFT HERE WHILE YOU WROTE', 'Your words stay here, to read and copy.'])
    expect(read(host, 'pane-meta')).toEqual([
      'It left here just now. The same words are told in any repository and acme/site.',
    ])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('show:gone')
    await host.tick(200)
    expect(marked()).toEqual([S7])
  })

  it('forgotten, with the same one told in another place and written there since: that is not it', async () => {
    const w = world()
    await wide(w)
    await theirs(w, 'memory::move', moving(w, SHOP, SITE))
    await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
    await begin()
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    unseen(w, 'memory::update', { ...at(w, SITE, 's7'), pinned: true })
    await back()
    expect(read(host, 'pane-where')).toEqual(['acme/shop · releases'])
    expect([marked(), host.prop('draft', 'value')]).toEqual([[], WORDS])
  })

  it('the new words taken back elsewhere, and what they were written again: they are with it', async () => {
    const w = world()
    await wide(w)
    await begin()
    await host.press('save')
    await host.tick(200)
    await begin(`${SHOP}/new1`, OTHER)
    unseen(w, 'memory::restore', {
      memories: ['new1', 's7'].map((id) => {
        const { revision } = find(w, SHOP, id)
        return { bank: SHOP, id, revision, ...(id === 's7' ? { to: Number(revision) - 1 } : {}) }
      }),
    })
    unseen(w, 'memory::update', { ...at(w, SHOP, 's7'), pinned: true })
    await back()
    expect([marked(), host.prop('draft', 'value')]).toEqual([[S7], OTHER])
    expect(read(host, 'pane-text')).toEqual([OLD])
  })
})

describe('words on their way', () => {
  it.each([
    ['lands', false],
    ['fails', true],
  ])('typed back to what it said, and left, when the Save %s', async (_, fails) => {
    const { hold, open } = gate()
    const w = world({ tells: false, wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await wide(w)
    await begin()
    if (fails) {
      // Refused: somebody changed it, and nobody told.
      unseen(w, 'memory::update', { ...at(w, SHOP, 's7'), pinned: true })
    }
    await host.press('save')
    await host.type('draft', OLD)
    await host.select('table', S6)
    open()
    await host.tick(700)
    if (fails) {
      expect(marked()).toEqual([])
      await host.select('table', S7)
      expect(shown(host, 'draft')).toBe(false)
      return
    }
    // It says the new words now: the old ones are the change.
    expect(marked()).toEqual([`${SHOP}/new1`])
    await host.select('table', `${SHOP}/new1`)
    expect(host.prop('draft', 'value')).toBe(OLD)
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('save')
    expect(wrote().at(-1)).toEqual([SHOP, 'new1', OLD])
  })

  it('told in those very words by somebody else, there is nothing to say of it or to save', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::correct', reword(w, 's7', WORDS))
    expect(read(host, 'pane-text')).toEqual([WORDS])
    expect([shown(host, 'meanwhile'), marked(), host.prop('save', 'enabled')]).toEqual([false, [], false])
    // What is typed on goes on from there.
    await host.type('draft', `${WORDS} Mira sends them.`)
    expect([shown(host, 'meanwhile'), marked()]).toEqual([false, [`${SHOP}/new1`]])
    await host.press('save')
    expect(wrote()).toEqual([[SHOP, 'new1', `${WORDS} Mira sends them.`]])
  })

  const late: [string, string, (key: string) => Promise<void>][] = [
    [
      'a Save',
      'memory::correct',
      async (key) => {
        await begin(key)
        await host.press('save')
      },
    ],
    [
      '“That’s right”',
      'memory::update',
      async (key) => {
        await host.select('table', key)
        await host.press(`right:${key}`)
      },
    ],
    [
      '“Forget it”',
      'memory::delete',
      async (key) => {
        await host.select('table', key)
        await host.press(`forget:${key}`)
      },
    ],
    [
      'another place',
      'memory::move',
      async (key) => {
        await host.select('table', key)
        await host.select('told', 'where')
        await host.press('pick:acme/site')
      },
    ],
  ]
  it.each(late)('%s that is answered late leaves what is written meanwhile over another alone', async (_, fn, does) => {
    const { hold, open } = gate()
    await wide(world({ wait: (called) => (called === fn ? hold : undefined) }))
    await does(S7)
    await begin(S6, OTHER)
    const field = host.find('draft').id
    open()
    await host.tick(700)
    expect(host.findAll('draft').map((n) => [n.id, n.props?.value])).toEqual([[field, OTHER]])
    expect([host.prop('table', 'selected'), marked()]).toEqual([S6, [S6]])
  })

  it.each([
    ['find', S7, S6],
    ['week', `${YOU}/y4`, S6],
  ])('in a list (%s) too: the row that is open by then stays open', async (list, one, other) => {
    const { hold, open } = gate()
    await phone(list, world({ wait: (called) => (called === 'memory::update' ? hold : undefined) }))
    const row = async (key: string, tag: string) => {
      if (!shown(host, `${tag}:${key}`)) await host.press(`text:${key}`)
      await host.press(`${tag}:${key}`)
    }
    await row(one, 'right')
    await row(other, 'change')
    await host.type('draft', OTHER)
    const field = host.find('draft').id
    open()
    await host.tick(700)
    expect(host.findAll('draft').map((n) => [n.id, n.props?.value])).toEqual([[field, OTHER]])
  })

  it.each([
    ['reworded', (w: World) => theirs(w, 'memory::correct', reword(w, 's7', OTHER)), `${SHOP}/new1`],
    ['moved', (w: World) => theirs(w, 'memory::move', moving(w, SHOP, SITE)), null],
    ['forgotten', (w: World) => theirs(w, 'memory::delete', { bank: SHOP, id: 's7' }), null],
  ])('%s elsewhere and left, the next place shows a row of its own', async (_, does, to) => {
    const w = world()
    await wide(w)
    await begin()
    await does(w)
    await host.tick(700)
    await host.press('leave')
    for (const view of [SHOP, 'all', YOU]) {
      await host.press(`show:${view}`)
      await host.tick(200)
      const picked = host.prop('table', 'selected')
      expect(rows().map((r) => r.key)).toContain(picked)
      expect(read(host, 'pane-text')).toEqual([rows().find((r) => r.key === picked)?.cells[0]])
      if (to && view === SHOP) expect(rows().map((r) => r.key)).toContain(to)
    }
  })

  it('told before the Save is answered, nothing says that they change nothing', async () => {
    const { hold, open } = gate()
    await wide(world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) }))
    await begin()
    const same = () =>
      shown(host, 'draft-diff') &&
      host.prop('draft-diff', 'visible') !== false &&
      host.prop('draft-diff', 'before') === host.prop('draft-diff', 'after')
    await host.press('save')
    expect([same(), host.prop('save', 'loading')]).toEqual([false, true])
    // The worker tells it, and the answer is still on its way.
    await host.tick(200)
    expect([read(host, 'pane-text'), same(), host.prop('save', 'loading')]).toEqual([[WORDS], false, true])
    open()
    await host.tick(200)
    expect(shown(host, 'draft')).toBe(false)
  })

  it('in a week, a memory with new words has one row, and typing goes on in the same field', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await phone('week', w)
    const key = `${YOU}/y4`
    if (!shown(host, `change:${key}`)) await host.press(`text:${key}`)
    await host.press(`change:${key}`)
    await host.type('draft', WORDS)
    const field = host.find('draft').id
    await host.press('save')
    const more = `${WORDS} Mira sends them.`
    await host.type('draft', more)
    open()
    await host.tick(700)
    expect(host.findAll('draft').map((n) => [n.id, n.props?.value])).toEqual([[field, more]])
    expect(tags('days', 'day:')).not.toContain(key)
    expect(tags('days', 'day:')).toContain(`${YOU}/new1`)
  })

  it('of a place that is deleted, they can still be found', async () => {
    const w = world()
    await wide(w)
    await begin()
    await host.select('table', `${YOU}/y1`)
    w.trashed.add(SHOP)
    await back()
    expect(marked()).toEqual([])
    await host.press('show:gone')
    await host.tick(200)
    expect(marked()).toEqual([S7])
    await host.select('table', S7)
    expect([read(host, 'pane-text'), host.prop('draft', 'value')]).toEqual([[OLD], WORDS])
  })
})
