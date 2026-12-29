/** Where words go with a memory that somebody else took elsewhere: what the worker's records say, and how much is asked. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, elsewhere, find, gate, read, shown, undoing, type World, world } from './fake'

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
const NEW = `${SHOP}/new1`

async function wide(w: World = world(), ui = {}) {
  host = await app(w, { ui, env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
  await host.mount('root')
  await host.tick(10)
}
const begin = async (key = S7, words = WORDS) => {
  await host.select('table', key)
  await host.press(`change:${key}`)
  await host.type('draft', words)
}
const rows = () => host.items('table') as { key: string; cells: unknown[] }[]
const row = (key: string) => rows().filter((r) => r.key === key)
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
/** Read again whole, as after an outage. */
const back = async () => {
  await host.env({ online: false })
  await host.env({ online: true })
  await host.tick(200)
}
const events = async (...of: [bank: string, id?: string][]) => {
  for (const [bank, id] of of) {
    const event = { event_type: 'updated', bank, ...(id ? { memory: { id } } : {}) }
    await host.emitObserved('memory::on-item-changed', event as never)
  }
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
const pin = (w: World, bank: string, id = 's7') =>
  unseen(w, 'memory::update', { ...at(w, bank, id), pinned: !find(w, bank, id).pinned })
/** Told in another place too, and learnt when this one was: moved there once, and then said here again. */
const twin = async (w: World) => {
  await theirs(w, 'memory::move', moving(w, SHOP, YOU))
  await theirs(w, 'memory::save', { bank: SHOP, text: OLD })
  expect(find(w, SHOP, 's7').created_at).toBe(find(w, YOU, 's7').created_at)
}
/** The new words of s7 are taken back, in one write. */
const undone = (w: World) =>
  unseen(w, 'memory::restore', {
    memories: ['new1', 's7'].map((id) => {
      const { revision } = find(w, SHOP, id)
      return { bank: SHOP, id, revision, ...(id === 's7' ? { to: Number(revision) - 1 } : {}) }
    }),
  })
const written = async () => {
  await begin()
  await host.press('save')
  await host.tick(200)
  await begin(NEW, OTHER)
}

describe('one that is told in another place too, learnt at the same moment', () => {
  const goes: [string, (w: World) => void, string][] = [
    ['and is written there since: it is where it was taken in that instant', (w) => pin(w, YOU), SITE7],
    ['and is left as it was: it is the one written since', (w) => pin(w, SITE), SITE7],
    [
      'and goes on from where it was taken: nobody can say which it is, and they stay',
      (w) => {
        pin(w, SITE)
        unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
        pin(w, YOU)
      },
      '',
    ],
  ]
  it.each(goes)('%s', async (_, then, key) => {
    const w = world()
    await wide(w)
    await twin(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    then(w)
    await back()
    expect(marked()).toEqual(key ? [key] : [])
    expect(read(host, 'pane-where')).toEqual([`${key ? 'acme/site' : 'acme/shop'} · releases`])
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('said again and taken elsewhere in one instant, that it was taken is what counts', async () => {
    const w = world()
    await wide(w)
    await begin()
    host.clock += 1000
    answersOf(w)['memory::update']({ ...at(w, SHOP, 's7'), again: true }, host)
    answersOf(w)['memory::move'](moving(w, SHOP, SITE), host)
    pin(w, SITE)
    await back()
    expect(marked()).toEqual([SITE7])
  })

  it('and is written in the very instant this one is taken elsewhere: nobody can say which it is', async () => {
    const w = world()
    await wide(w)
    await twin(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    answersOf(w)['memory::update']({ ...at(w, YOU, 's7'), pinned: true }, host)
    expect(find(w, YOU, 's7').updated_at).toBe(find(w, SITE, 's7').updated_at)
    await back()
    expect([marked(), read(host, 'pane-where')]).toEqual([[], ['acme/shop · releases']])
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('learnt another day, the same words in another place are another memory', async () => {
    const w = world()
    await wide(w)
    await theirs(w, 'memory::save', { bank: YOU, text: OLD })
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    pin(w, SITE)
    pin(w, YOU)
    await back()
    expect(marked()).toEqual([SITE7])
  })

  it.each([
    ['left as it was, the words go back with this one', false],
    ['written since too, nobody can say which it is, and they stay', true],
  ])('new words taken back here, and that one %s', async (_, since) => {
    const w = world()
    await wide(w)
    await twin(w)
    await written()
    undone(w)
    if (since) pin(w, YOU)
    await back()
    expect(marked()).toEqual(since ? [] : [S7])
    expect(host.prop('draft', 'value')).toBe(OTHER)
    expect(read(host, 'pane-text')).toEqual([since ? WORDS : OLD])
  })
})

describe('new words taken back elsewhere, and told', () => {
  it('in two steps, the one that is back first', async () => {
    const w = world()
    await wide(w)
    await written()
    undone(w)
    await events([SHOP, 's7'])
    pin(w, SHOP)
    await events([SHOP, 's7'], [SHOP, 'new1'])
    expect([marked(), host.prop('draft', 'value')]).toEqual([[S7], OTHER])
  })

  it('with no word of which ones: the place is read whole', async () => {
    const w = world()
    await wide(w)
    await written()
    undone(w)
    // Another one is written after that.
    pin(w, SHOP, 's6')
    await events([SHOP])
    expect([marked(), host.prop('draft', 'value')]).toEqual([[S7], OTHER])
  })

  it('and forgotten since: they stay, and are not another one’s that was written after it', async () => {
    const w = world()
    await wide(w)
    await written()
    undone(w)
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    pin(w, SHOP, 's6')
    await back()
    expect([marked(), read(host, 'pane-text'), host.prop('draft', 'value')]).toEqual([[], [WORDS], OTHER])
  })
})

describe('a key that another memory had for a while', () => {
  it('its own again while the app was away, and forgotten still: it has one row under “Gone”, with the words', async () => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    const before = Number(find(w, SHOP, 's6').revision)
    await theirs(w, 'memory::correct', reword(w, 's6', OLD))
    unseen(w, 'memory::restore', {
      memories: [
        { bank: SHOP, id: 's6', revision: find(w, SHOP, 's6').revision, to: before },
        { bank: SHOP, id: 's7', revision: find(w, SHOP, 's7').revision, to: Number(find(w, SHOP, 's7').revision) - 1 },
      ],
    })
    expect(find(w, SHOP, 's7').invalid_at).toBeDefined()
    await back()
    await host.press('show:gone')
    await host.tick(200)
    expect(rows().filter((r) => r.cells[0] === OLD)).toHaveLength(1)
    expect(marked()).toEqual([S7])
    // It is asked for by the id the worker knows it by.
    const ids = called(host, 'memory::list').flatMap((p) => (p.ids as string[] | undefined) ?? [])
    expect(new Set(ids)).toEqual(new Set(['s6', 's7']))
  })
})

describe('what is asked of the worker, and when it does not answer', () => {
  it('nothing of where one went that no words were begun for', async () => {
    const w = world()
    await wide(w)
    await begin(S6, OTHER)
    // It is looked for in the places nothing was told of too.
    const asked = () => called(host, 'memory::list').filter((p) => p.bank === YOU && p.ids).length
    expect(asked()).toBe(0)
    await theirs(w, 'memory::move', moving(w, SHOP, SITE))
    expect([row(S7), row(SITE7).length]).toEqual([[], 1])
    expect(asked()).toBe(0)
    await theirs(w, 'memory::move', moving(w, SHOP, SITE, 's6'))
    expect(asked()).toBe(1)
  })

  it('it can’t say where it is: the rest is read, the words stay, and go along once it says', async () => {
    let down = true
    const w = world({
      wait: (fn, p) =>
        down && fn === 'memory::list' && p.bank === YOU && p.ids ? Promise.reject(new Error('down')) : undefined,
    })
    await wide(w)
    await begin()
    await theirs(w, 'memory::move', moving(w, SHOP, SITE))
    expect([row(S7), row(SITE7).length, marked()]).toEqual([[], 1, []])
    expect([read(host, 'pane-where'), host.prop('draft', 'value')]).toEqual([['acme/shop · releases'], WORDS])
    down = false
    await back()
    expect([marked(), host.prop('draft', 'value')]).toEqual([[SITE7], WORDS])
  })

  it('records that say each took the place of the other end nowhere: the words stay', async () => {
    const w = world()
    await wide(w)
    await begin()
    host.clock += 1000
    for (const [id, into] of [
      ['s7', 's6'],
      ['s6', 's7'],
    ]) {
      const m = find(w, SHOP, id)
      Object.assign(m, {
        invalid_at: host.clock,
        updated_at: host.clock,
        superseded_by: into,
        revision: Number(m.revision) + 1,
      })
    }
    await back()
    expect([row(S7), row(S6), host.prop('draft', 'value')]).toEqual([[], [], WORDS])
  })

  it('moved, told there first and written since, it has one row there, as it is now', async () => {
    const w = world()
    await wide(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SITE, 's7'])
    expect(row(SITE7)).toHaveLength(1)
    const before = row(SITE7)[0].cells
    pin(w, SITE)
    await events([SHOP, 's7'])
    expect(row(SITE7)).toHaveLength(1)
    expect(row(SITE7)[0].cells).not.toEqual(before)
    expect(marked()).toEqual([SITE7])
  })

  it('found there, and forgotten here before that was answered: it does not come back', async () => {
    const [found, after] = [gate(), gate()]
    let held = 0
    const w = world({
      wait: (fn, p) =>
        fn === 'memory::list' && p.bank === SITE && p.ids ? [undefined, found.hold, after.hold][held++] : undefined,
    })
    await wide(w)
    // Its place was read, and says nothing yet of the one it left.
    held = 9
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SITE, 's7'])
    held = 0
    await events([SHOP, 's7'])
    // Where it can be was answered, and what it says there is on its way.
    expect(held).toBe(2)
    await host.select('table', SITE7)
    await host.tick(600)
    await host.press('leave')
    await host.press(`forget:${SITE7}`)
    expect(row(SITE7)).toEqual([])
    found.open()
    await host.tick(20)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
    after.open()
    await host.tick(200)
    expect(row(SITE7)).toEqual([])
  })
})

describe('an answer that comes after what somebody wrote since was read', () => {
  it('leaves what is told now', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::update' ? hold : undefined) })
    await wide(w)
    await host.select('table', S7)
    await host.press(`right:${S7}`)
    await host.tick(200)
    pin(w, SHOP)
    await events([SHOP, 's7'])
    const now = row(S7)
    w.tells = false
    open()
    await host.tick(20)
    expect(row(S7)).toEqual(now)
  })

  it('is read again, when all of it was read while it was on its way', async () => {
    const { hold, open } = gate()
    const w = world({ tells: false, wait: (fn) => (fn === 'memory::move' ? hold : undefined) })
    await wide(w)
    await host.select('table', S7)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
    await back()
    expect([row(S7), row(SITE7)]).toEqual([[], []])
    open()
    await host.tick(200)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
  })

  it('and when it was asked for with that reading on its way', async () => {
    const [answer, banks] = [gate(), gate()]
    let slow = false
    const w = world({
      tells: false,
      wait: (fn) =>
        fn === 'memory::move' ? answer.hold : slow && fn === 'memory::bank::list' ? banks.hold : undefined,
    })
    await wide(w)
    await host.select('table', S7)
    await host.select('told', 'where')
    slow = true
    await back()
    await host.press('pick:acme/site')
    unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
    banks.open()
    await host.tick(700)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
    answer.open()
    await host.tick(200)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
  })

  it('and when all of it is being read as it comes', async () => {
    const [answer, reads] = [gate(), gate()]
    let slow = false
    const w = world({
      tells: false,
      wait: (fn) => (fn === 'memory::move' ? answer.hold : slow && fn === 'memory::list' ? reads.hold : undefined),
    })
    await wide(w)
    await host.select('table', S7)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
    slow = true
    await back()
    answer.open()
    await host.tick(20)
    expect(row(SITE7)).toHaveLength(1)
    reads.open()
    await host.tick(200)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
  })

  it('an Undo’s, of one that was taken elsewhere since: the words are there still', async () => {
    const [saved, undoing_] = [gate(), gate()]
    const w = world({
      wait: (fn) => ({ 'memory::correct': saved.hold, 'memory::restore': undoing_.hold })[fn],
    })
    await wide(w, undoing)
    await begin()
    await host.press('save')
    await host.type('draft', `${WORDS} Mira sends them.`)
    saved.open()
    await host.tick(200)
    // The worker took it back, and has not said so yet.
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
    await theirs(w, 'memory::move', moving(w, SHOP, SITE))
    expect(marked()).toEqual([SITE7])
    w.tells = false
    undoing_.open()
    await host.tick(20)
    expect([marked(), host.prop('table', 'selected')]).toEqual([[SITE7], SITE7])
    expect(host.prop('draft', 'value')).toBe(`${WORDS} Mira sends them.`)
  })

  it('and goes on from there, when it was given other words again', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await wide(w)
    await begin()
    await host.press('save')
    await host.tick(200)
    await theirs(w, 'memory::correct', reword(w, 'new1', OTHER))
    open()
    await host.tick(200)
    expect([read(host, 'pane-text'), shown(host, 'draft')]).toEqual([[OTHER], false])
    expect(row(String(host.prop('table', 'selected')))).toHaveLength(1)
  })
})

describe('another memory takes the place of one that words are begun for', () => {
  const takes: [string, (w: World) => Promise<unknown>, string][] = [
    [
      'one there was',
      (w) =>
        theirs(w, 'memory::supersede', {
          ...at(w, SHOP, 's7'),
          superseded_by: 's6',
          expected_superseded_by: { revision: find(w, SHOP, 's6').revision },
        }),
      S6,
    ],
    [
      'one the nightly pass writes',
      (w) => theirs(w, 'memory::correct', { ...at(w, SHOP, 's7'), text: OTHER, reason: 'It was wrong.' }),
      NEW,
    ],
  ]
  // “Take these” are the words it has: there is nothing to save, or to leave.
  const answers = [['theirs'], ['mine', 'leave'], ['mine', 'save']]
  const cases = takes.flatMap(([what, take, key]) => answers.map((presses) => ({ what, take, key, presses })))
  it.each(cases)('$what, answered with $presses: it is found where it went', async (c) => {
    const w = world()
    await wide(w)
    await begin()
    const { created_at } = find(w, SHOP, 's7')
    await c.take(w)
    expect(find(w, SHOP, c.key.split('/')[1]).created_at).not.toBe(created_at)
    expect(read(host, 'meanwhile')[0]).toBe('IT WAS REPLACED WHILE YOU WROTE')
    const [answer, then] = c.presses
    await host.press(answer)
    expect(host.prop('table', 'selected')).toBe(c.key)
    if (then) await host.press(then)
    expect(shown(host, 'draft')).toBe(false)
    await host.tick(200)
    for (const again of [() => undefined, back]) {
      await again()
      await host.press('show:gone')
      await host.tick(200)
      expect(row(S7).map((r) => r.cells[0])).toEqual([OLD])
      await host.press('show:all')
    }
    const page = await host.mount('memory', { bank: SHOP, id: 's7' } as never)
    await host.tick(700)
    expect(read(host, 'left')[0]).toBe('Replaced just now')
    await host.unmount(page)
    await host.mount('find', { view: 'gone' } as never)
    await host.tick(700)
    expect(shown(host, `gone:${S7}`)).toBe(true)
  })
})

describe('the next one, after an answer', () => {
  const next = async (n: number, then: (w: World, key: string) => Promise<unknown>) => {
    const w = world()
    await wide(w)
    const keys = rows().map((r) => r.key)
    await host.select('table', keys[n])
    await then(w, keys[n + 1])
    await host.press(`right:${keys[n]}`)
    await host.tick(200)
    return { keys, picked: host.prop('table', 'selected') }
  }
  const split = (key: string) => key.split('/') as [string, string]

  it('is the one that was, with other words by now', async () => {
    const { picked, keys } = await next(2, (w, key) => {
      const [bank, id] = split(key)
      return theirs(w, 'memory::correct', reword(w, id, 'It has other words by now.', bank))
    })
    expect(row(String(picked)).map((r) => r.cells[0])).toEqual(['It has other words by now.'])
    expect(keys).not.toContain(picked)
  })

  it('is the one after that, when it is another memory that has its words now, or none has', async () => {
    const { picked, keys } = await next(2, async (w, key) => {
      const [bank, id] = split(key)
      const text = String(find(w, bank, id).text)
      await theirs(w, 'memory::delete', { bank, id })
      const other = rows().at(-1)?.key as string
      expect(split(other)[0]).toBe(bank)
      await theirs(w, 'memory::correct', reword(w, split(other)[1], text, bank))
      expect(row(key)).toHaveLength(1)
    })
    expect(picked).toBe(keys[4])
  })
})

describe('the next one, after one that is told again', () => {
  it.each([
    ['j', 'x8'],
    ['k', 'x1'],
  ])('is one that is not told, as they all are there: %s', async (key, id) => {
    await wide()
    await host.press('show:gone')
    await host.tick(200)
    expect(rows().map((r) => r.key.split('/')[1])).toEqual(expect.arrayContaining(['x1', 'x3', 'x8']))
    await host.select('table', `${YOU}/x3`)
    await host.press('pane-back')
    await host.tick(200)
    expect(row(`${YOU}/x3`)).toEqual([])
    await host.shortcut(key)
    expect(host.prop('table', 'selected')).toBe(`${SHOP}/${id}`)
  })
})

describe('where it went, and the worker takes a while to say', () => {
  const slow = () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn, p) => (fn === 'memory::list' && p.bank === YOU && p.ids ? hold : undefined) })
    return { w, open }
  }
  it('a moment: it goes there in one step, with the same field under the person’s hand', async () => {
    const { w, open } = slow()
    await wide(w)
    await begin()
    const field = host.find('draft').id
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SHOP, 's7'])
    expect([row(S7).length, host.find('draft').id]).toEqual([1, field])
    open()
    await host.tick(20)
    expect([row(S7).length, marked(), host.find('draft').id]).toEqual([0, [SITE7], field])
  })

  it.each([
    ['what changed', (() => events([SHOP, 's7'], [SHOP, 'new1'])) as () => Promise<void>],
    ['all of it', back],
  ])('long: %s is drawn meanwhile, and the words go along when it is known', async (_, reads) => {
    const { w, open } = slow()
    await wide(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    unseen(w, 'memory::save', { bank: SHOP, text: OTHER })
    await reads()
    await host.tick(600)
    expect([row(S7).length, row(NEW).length]).toEqual([0, 1])
    expect([marked(), host.prop('draft', 'value')]).toEqual([[], WORDS])
    open()
    await host.tick(20)
    expect([marked(), host.prop('draft', 'value')]).toEqual([[SITE7], WORDS])
    expect(row(SITE7)).toHaveLength(1)
  })
})

describe('where it went, said after all of it was read again', () => {
  it('has no row, when it was forgotten there since', async () => {
    const { hold, open } = gate()
    let asked = 0
    const w = world({
      wait: (fn, p) => (fn === 'memory::list' && p.bank === SITE && p.ids && ++asked === 2 ? hold : undefined),
    })
    await wide(w)
    await begin()
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SHOP, 's7'])
    await host.tick(600)
    expect([asked, row(S7)]).toEqual([2, []])
    await host.press('leave')
    unseen(w, 'memory::delete', { bank: SITE, id: 's7' })
    await back()
    open()
    await host.tick(200)
    expect([row(S7), row(SITE7)]).toEqual([[], []])
  })
})

describe('words on their way, and what is typed on', () => {
  it('told before it is answered, they are the person’s own: nothing says it changed', async () => {
    const { hold, open } = gate()
    await wide(world({ wait: (fn) => (fn === 'memory::correct' ? hold : undefined) }))
    await begin()
    await host.press('save')
    await host.type('draft', `${WORDS} Mira sends them.`)
    await host.tick(200)
    expect([read(host, 'pane-text'), shown(host, 'meanwhile')]).toEqual([[WORDS], false])
    open()
    await host.tick(200)
    expect([shown(host, 'meanwhile'), marked()]).toEqual([false, [NEW]])
  })

  it('what it said before, and the Save taken back: it says that again, and there is nothing to save', async () => {
    const { hold, open } = gate()
    await wide(world({ tells: false, wait: (fn) => (fn === 'memory::correct' ? hold : undefined) }), undoing)
    await begin()
    await host.press('save')
    await host.type('draft', OLD)
    open()
    await host.tick(200)
    expect(read(host, 'pane-text')).toEqual([OLD])
    expect([marked(), shown(host, 'meanwhile'), host.prop('save', 'enabled')]).toEqual([[], false, false])
  })

  it('what it says still, and the Save fails: the field stays under the person’s hand', async () => {
    const { hold, open } = gate()
    const w = world({ tells: false, wait: (fn) => (fn === 'memory::correct' ? hold : undefined) })
    await wide(w)
    await begin()
    pin(w, SHOP)
    const field = host.find('draft').id
    await host.press('save')
    await host.type('draft', OLD)
    open()
    await host.tick(700)
    expect(host.findAll('draft').map((n) => [n.id, n.props?.value])).toEqual([[field, OLD]])
  })
})

describe('a list on the phone', () => {
  const phone = async (name: string, w: World, params: Json = {}, ui = {}) => {
    host = await app(w, { ui, env: { windowClass: 'compact', width: 390, height: 844 } } as never)
    await host.mount(name, params as never)
    await host.tick(10)
  }
  const cards = (inside: string, of: string): string[] => {
    const out: string[] = []
    const walk = (node: ReturnType<TestHost['find']>) => {
      const tag = node.props?.testTag
      if (typeof tag === 'string' && tag.startsWith(of)) out.push(tag.slice(of.length))
      for (const all of Object.values(node.slots ?? {})) for (const child of all) walk(child)
    }
    walk(host.find(inside))
    return out
  }

  it('one that turns out to be the open one has one row, and it stays open', async () => {
    const w = world()
    await phone('find', w)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SITE, 's7'])
    await host.press(`text:${SITE7}`)
    expect(shown(host, 'draft')).toBe(false)
    await events([SHOP, 's7'])
    const at7 = cards('found', 'row:').filter((key) => key.endsWith('/s7'))
    expect(at7).toEqual([SITE7])
    expect(host.prop('draft', 'value')).toBe(WORDS)
    // And when it leaves, till the person has read it.
    await theirs(w, 'memory::delete', { bank: SITE, id: 's7' })
    expect(cards('found', 'row:')).toContain(SITE7)
    expect(host.prop('draft', 'value')).toBe(WORDS)
  })

  it('said late where it went, with its row open: it has one row there', async () => {
    const { hold, open } = gate()
    const w = world({ wait: (fn, p) => (fn === 'memory::list' && p.bank === YOU && p.ids ? hold : undefined) })
    await phone('find', w)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    unseen(w, 'memory::move', moving(w, SHOP, SITE))
    await events([SITE, 's7'])
    await events([SHOP, 's7'])
    await host.tick(600)
    open()
    await host.tick(20)
    expect(cards('found', 'row:').filter((key) => key.endsWith('/s7'))).toEqual([SITE7])
    expect(host.findAll('draft').map((n) => n.props?.value)).toEqual([WORDS])
  })

  it('forgotten, and the same words told in another place: its page says that it left, and where they are', async () => {
    const w = world()
    await phone('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::save', { bank: YOU, text: OLD })
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'left')).toEqual(['Left here just now', 'The same words are told in any repository.'])
    // Its words changed in place there, it has the same id and says something else.
    await theirs(w, 'memory::update', { ...at(w, YOU, 's7'), text: OTHER })
    expect(read(host, 'left')[0]).toBe('Forgotten just now')
  })

  it('forgotten elsewhere with its row closed, it has its row still, that says they are not saved, till they are left', async () => {
    const w = world()
    // The only one it knows, and no rule beside it.
    for (const bank of Object.keys(w.records)) w.records[bank] = w.records[bank].filter((m) => m.id === 's7')
    w.rules = {}
    await phone('root', w)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press(`text:${S7}`)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(shown(host, 'empty')).toBe(false)
    expect(read(host, `row:${S7}`)).toEqual([OLD, 'not saved'])
    await host.press(`place:${YOU}`)
    expect(shown(host, `row:${S7}`)).toBe(false)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('leave')
    expect([shown(host, 'empty'), shown(host, `row:${S7}`)]).toEqual([true, false])
  })

  // Its row was closed meanwhile, and is opened again for them.
  it.each([
    ['forgotten', 'Forgotten just now', (w: World) => theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })],
    [
      'replaced',
      'Replaced just now',
      (w: World) => theirs(w, 'memory::correct', { ...at(w, SHOP, 's7'), text: OTHER, reason: 'It was wrong.' }),
    ],
    [
      'taken elsewhere, and nobody can say where',
      'Told in acme/site now',
      async (w: World) => {
        // What it is asked of that never comes.
        w.wait = (fn, p) => (fn === 'memory::list' && p.bank === YOU && p.ids ? gate().hold : undefined)
        await theirs(w, 'memory::move', moving(w, SHOP, SITE))
        await host.tick(600)
      },
    ],
    [
      'replaced by the person, with a new one',
      'Replaced just now',
      async () => {
        const sheet = await host.mount('new', { bank: SHOP } as never)
        await host.tick(10)
        await host.type('text', 'Releases leave on Fridays, before 17:00.')
        await host.tick(700)
        expect(read(host, 'knows')).toContain(OLD)
        await host.select({ testTag: 'keep', type: 'Segmented' } as never, 1)
        await host.press('remember')
        await host.unmount(sheet)
      },
    ],
  ])('%s, and its words left: the row says how it left, and nothing else is asked', async (_, news, leaves) => {
    const w = world()
    await phone('root', w)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    await host.press(`change:${S7}`)
    await host.type('draft', WORDS)
    await host.press(`text:${S7}`)
    await leaves(w)
    await host.press(`text:${S7}`)
    expect(host.prop('draft', 'value')).toBe(WORDS)
    await host.press('leave')
    expect(read(host, 'news')).toEqual([news])
    for (const tag of ['right', 'change', 'forget']) expect(shown(host, `${tag}:${S7}`)).toBe(false)
    await host.press('got')
    expect(shown(host, `row:${S7}`)).toBe(false)
  })

  it('gone with no word of how, it says no more than that', async () => {
    const w = world()
    await phone('root', w)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${S7}`)
    unseen(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await back()
    expect(read(host, 'news')).toEqual(['Not told any more'])
  })

  /** Its key is another one's, that says the same, and then does not. */
  const ends: [string, (w: World) => Promise<unknown>, string][] = [
    ['is told', (w) => theirs(w, 'memory::delete', { bank: SHOP, id: 's7' }), ''],
    ['says it', (w) => theirs(w, 'memory::update', { ...at(w, SHOP, 's7'), text: OTHER }), ` by “${OTHER}”`],
  ]
  it.each(ends)('its key another memory’s, that one says the same for as long as it %s', async (_, then, by) => {
    const w = world()
    await phone('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', WORDS)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::correct', reword(w, 's6', OLD))
    expect(read(host, 'left')[0]).toBe('Another memory says the same now')
    await then(w)
    expect(read(host, 'left')[0]).toBe('Replaced just now')
    await host.mount('find', { view: 'gone' } as never)
    await host.tick(700)
    const kept = cards('found', 'gone:').filter((key) => read(host, `gone:${key}`)[1].includes('not saved'))
    expect(kept.map((key) => read(host, `gone:${key}`)[1])).toEqual([`acme/shop · not saved · replaced today${by}`])
  })

  it.each(ends)('and in the pane beside the table, for as long as it %s', async (_, then, by) => {
    const w = world()
    await wide(w)
    await begin()
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::correct', reword(w, 's6', OLD))
    await host.press('show:gone')
    await host.select('table', marked()[0])
    expect(read(host, 'pane-meta')).toEqual(['Another memory says the same now.'])
    await then(w)
    expect(read(host, 'pane-meta')).toEqual([`Replaced just now${by}.`])
  })

  it('its key another memory’s now, there is no id of its own to copy', async () => {
    const w = world()
    const offered: string[][] = []
    const actionMenu = (...given: unknown[]) => {
      const { actions } = given.find((x) => (x as Json | null)?.actions) as { actions: { label: string }[] }
      offered.push(actions.map((a) => a.label))
      return -1
    }
    await phone('memory', w, { bank: SHOP, id: 's7' }, { actionMenu })
    await host.press('more')
    await host.press('change')
    await host.type('draft', WORDS)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::correct', reword(w, 's6', OLD))
    await host.press('more')
    expect(offered).toEqual([['Copy the words', 'Copy its id'], ['Copy the words']])
  })

  it('in a week, forgotten elsewhere under the person’s hand: the field and the words are there still', async () => {
    const w = world()
    await phone('week', w)
    const key = `${YOU}/y4`
    if (!shown(host, `change:${key}`)) await host.press(`text:${key}`)
    await host.press(`change:${key}`)
    await host.type('draft', WORDS)
    const field = host.find('draft').id
    await theirs(w, 'memory::delete', { bank: YOU, id: 'y4' })
    expect(host.findAll('draft').map((n) => [n.id, n.props?.value])).toEqual([[field, WORDS]])
  })
})
