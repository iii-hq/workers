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

  it('forgotten, and the same words told in another place: its page says that it left, and where they are', async () => {
    const w = world()
    await phone('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::save', { bank: YOU, text: OLD })
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'left')).toEqual(['Left here just now', 'The same words are told in any repository.'])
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
