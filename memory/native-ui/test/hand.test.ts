/**
 * A tap acts on what was shown when the finger came down, once: what changes
 * by itself does not take its place under the finger, and a second tap of one
 * press is no second answer.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, memoryOf, NOW, SHOP, YOU } from './data'
import { answersOf, app, called, elsewhere, find, gate, lands, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const WRITES = ['update', 'delete', 'supersede', 'correct', 'move', 'restore', 'save']
/** What this app wrote, in order: `delete s8@1`. */
const wrote = () =>
  host.requests
    .filter((r) => r.method === 'call')
    .map((r) => [String(r.args.fn ?? r.args.functionId), r.args.payload as Json] as const)
    .filter(([fn]) => WRITES.some((w) => fn === `memory::${w}`))
    .map(([fn, p]) => `${fn.slice(8)} ${p.id ?? ''}@${(p.expected_memory as Json | undefined)?.revision ?? ''}`)

async function page(name: string, w: World = world(), params: object = {}, options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount(name, params as never)
  await host.tick(400)
}
async function wide(w: World) {
  host = await app(w, { env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
  await host.mount('root')
  await host.tick(400)
}
async function widget(w: World, options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mountWidget('still', { params: {} as never, w: 344, h: 120 })
  await host.tick(400)
}
/** Somebody else writes, and this screen has just read it. */
const theirs = async (w: World, fn: string, payload: Json) => {
  const answer = await elsewhere(host, w, fn, payload)
  await host.tick(160)
  return answer
}
/** One more that runs out, sooner than all the others. */
const sooner = async (w: World) => {
  const at = NOW - 6.9 * 86_400_000
  w.records[SHOP].push(
    memoryOf('z1', '#500 waits for Leo.', { entities: ['releases'], created_at: at, updated_at: at, stated_at: at }),
  )
  await host.emitObserved('memory::on-item-changed', { event_type: 'created', bank: SHOP, memory: { id: 'z1' } })
  await host.tick(160)
}

describe('what changes by itself stays out from under the finger', () => {
  it('what runs out: one that ends sooner is no other answer', async () => {
    const w = world()
    await page('ending', w)
    const words = read(host, 'fate')[0]
    expect(words).toBe('#471 needs a second review from Mira.')
    await sooner(w)
    expect(host.prop('lanes', 'tracks')).toContainEqual(expect.objectContaining({ label: '#500 waits for Leo.' }))
    expect(read(host, 'fate')[0]).toBe(words)
    await lands(host, 'drop')
    expect(wrote()).toEqual(['delete s8@1'])
  })

  it('what runs out: forgotten elsewhere, it says so, and the next one is the person’s to ask for', async () => {
    const w = world()
    await page('ending', w)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's8' })
    expect(read(host, 'fate')[0]).toBe('#471 needs a second review from Mira.')
    expect(read(host, 'news')).toEqual(['Forgotten just now'])
    for (const tag of ['drop', 'still', 'stay']) await lands(host, tag)
    expect(wrote()).toEqual([])
    await host.press('got')
    expect(read(host, 'fate')[0]).toBe('Leo is on call this week.')
    expect(shown(host, 'news')).toBe(false)
  })

  it('what runs out: other words are read before they are answered', async () => {
    const w = world()
    await page('ending', w)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's8', text: '#471 needs a second review from Leo.' })
    expect(read(host, 'fate')[0]).toBe('#471 needs a second review from Leo.')
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    await lands(host, 'drop')
    expect(wrote()).toEqual([])
    await host.press('got')
    // The buttons are back where that one was: not yet for a finger that was on its way.
    await lands(host, 'drop')
    expect(wrote()).toEqual([])
    await host.press('drop')
    expect(wrote()).toEqual(['delete s8@2'])
  })

  it('what runs out: told for good elsewhere, no day ends it', async () => {
    const w = world()
    await page('ending', w, { bank: SHOP, id: 's17' })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's17', week: false })
    expect(read(host, 'fate')[0]).toBe('Leo is on call this week.')
    expect(read(host, 'news')).toEqual(['It stays now'])
    await lands(host, 'drop')
    expect(wrote()).toEqual([])
  })

  it('a page: Forget is not for words nobody read', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' })
    expect(read(host, 'words')).toEqual(['Releases leave on Mondays.'])
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    for (const tag of ['right', 'forget']) await lands(host, tag)
    // Nor what it is told in, nor for how long.
    await host.select('told', 'when')
    await lands(host, 'pick:In every chat')
    expect(wrote()).toEqual([])
    await host.press('got')
    expect(shown(host, 'news')).toBe(false)
    await host.press('forget')
    expect(wrote()).toEqual(['delete s7@4'])
  })

  it('Got it is of the words that were there, not of others that came under the finger', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' })
    await host.tick(700)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Sundays.' })
    await lands(host, 'got')
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    await host.press('got')
    expect(shown(host, 'news')).toBe(false)
  })

  it('Keep mine writes over the words that were there, not over others that came under the finger', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', 'Releases leave on Thursdays.')
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' })
    await host.tick(700)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Sundays.' })
    for (const tag of ['mine', 'theirs']) await lands(host, tag)
    expect(read(host, 'meanwhile')).toContain('Releases leave on Sundays.')
    expect(host.prop('draft', 'value')).toBe('Releases leave on Thursdays.')
    await host.press('mine')
    expect(shown(host, 'meanwhile')).toBe(false)
  })

  it('an open row: Forget is not of words that came under the finger', async () => {
    const w = world()
    await page('root', w)
    await host.press(`place:${SHOP}`)
    await host.press(`text:${SHOP}/s7`)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', again: true })
    await host.tick(700)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', again: true })
    for (const act of ['right', 'change', 'forget']) await lands(host, `${act}:${SHOP}/s7`)
    expect(wrote()).toEqual([])
    expect(shown(host, 'draft')).toBe(false)
    await host.press(`forget:${SHOP}/s7`)
    expect(wrote()).toEqual(['delete s7@5'])
  })

  it('a page: a count that changes is shown, and answered after a moment', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', again: true })
    expect(shown(host, 'news')).toBe(false)
    await lands(host, 'forget')
    expect(wrote()).toEqual([])
    await host.press('forget')
    expect(wrote()).toEqual(['delete s7@4'])
  })

  it('a page: forgotten elsewhere, Forget is not Bring it back', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'left')[0]).toBe('Forgotten just now')
    await lands(host, 'bring-back')
    expect(wrote()).toEqual([])
    await host.press('bring-back')
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
  })

  it('a row of the week, reworded', async () => {
    const w = world()
    await page('week', w)
    const key = `${YOU}/y4`
    await theirs(w, 'memory::update', { bank: YOU, id: 'y4', text: 'Ana is away until 4 January.' })
    expect(read(host, `day:${key}`)).toContain('Reworded just now')
    await lands(host, `forget:${key}`)
    expect(wrote()).toEqual([])
    await host.press('got')
    await host.press(`forget:${key}`)
    expect(wrote()).toEqual(['delete y4@2'])
  })

  it('a row of the book, forgotten: it stays where it was, and says so', async () => {
    const w = world()
    await page('root', w)
    const key = `${YOU}/y2`
    await host.press(`text:${key}`)
    const order = () => read(host, 'book').filter((t) => /^Ana /.test(t))
    const before = order()
    await theirs(w, 'memory::delete', { bank: YOU, id: 'y2' })
    expect(order()).toEqual(before)
    expect(read(host, `row:${key}`)).toContain('Forgotten just now')
    await lands(host, `right:${key}`)
    expect(wrote()).toEqual([])
    await host.press('got')
    expect(shown(host, `row:${key}`)).toBe(false)
  })

  it('a row that is being written in: the words are not lost with it', async () => {
    const w = world()
    await page('find', w)
    const key = `${SHOP}/s7`
    await host.press(`text:${key}`)
    await host.press(`change:${key}`)
    await host.type('draft', 'Releases leave on Thursdays.')
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(host.prop('draft', 'value')).toBe('Releases leave on Thursdays.')
    expect(read(host, 'meanwhile')).toEqual(['IT WAS FORGOTTEN WHILE YOU WROTE'])
  })

  it('the table: the one picked is gone, and the pane says it', async () => {
    const w = world()
    await wide(w)
    await host.select('table', `${SHOP}/s7`)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'pane-text')).toEqual(['Releases leave on Fridays, before 16:00.'])
    expect(read(host, 'pane-meta')).toEqual(['Forgotten just now. Kept on disk, told to nobody.'])
    await host.shortcut('delete')
    await host.shortcut('y')
    await lands(host, 'pane-back')
    expect(wrote()).toEqual([])
    // On from where it was.
    await host.shortcut('j')
    expect(read(host, 'pane-text')).not.toEqual(['Releases leave on Fridays, before 16:00.'])
    expect(read(host, 'pane-at')).not.toEqual(['1 of 45'])
  })

  it('the table: new words are read first, and a newer row is not the one picked', async () => {
    const w = world()
    await wide(w)
    expect(read(host, 'pane-at')).toEqual(['1 of 46'])
    await theirs(w, 'memory::save', { bank: YOU, text: 'Ana drinks tea.', entities: ['user'] })
    expect(read(host, 'pane-text')).toEqual(['Ana is away from 24 December to 4 January.'])
    expect(read(host, 'pane-at')).toEqual(['2 of 47'])
    await theirs(w, 'memory::update', { bank: YOU, id: 'y4', text: 'Ana is away until 4 January.' })
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    await host.shortcut('delete')
    await lands(host, `forget:${YOU}/y4`)
    expect(wrote()).toEqual([])
    await host.press('got')
    await host.shortcut('delete')
    expect(wrote()).toEqual([])
    await host.tick(1000)
    await host.shortcut('delete')
    expect(wrote()).toEqual(['delete y4@2'])
  })

  it('to look at: a question about other words is not the one answered', async () => {
    const w = world()
    await page('tidy', w)
    expect(read(host, 'choice:0')[0]).toBe('Postgres is backed up every 6 hours.')
    await theirs(w, 'memory::update', { bank: SHOP, id: 's10', text: 'Postgres is backed up every 2 hours.' })
    expect(read(host, 'choice:0')[0]).toBe('Postgres is backed up every 2 hours.')
    expect(read(host, 'news')).toEqual(['Reworded just now'])
    for (const tag of ['yes', 'no']) await lands(host, tag)
    expect(wrote()).toEqual([])
    await host.press('got')
    expect(read(host, 'choice:0')[0]).toBe('Postgres is backed up every 2 hours.')
    await host.press('yes')
    expect(wrote()).toEqual(['supersede s9@1'])
  })

  it('to look at: one of the two is gone, and the next question waits to be asked for', async () => {
    const w = world()
    await page('tidy', w)
    const title = read(host, 'question')[0]
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's9' })
    expect(read(host, 'question')[0]).toBe(title)
    expect(read(host, 'news')).toEqual(['Forgotten just now'])
    await lands(host, 'yes')
    expect(wrote()).toEqual([])
    await host.press('got')
    expect(read(host, 'question')[0]).toBe('Said twice, in other words')
  })
})

describe('new words, and what is known already', () => {
  const text = 'Mira owns billing now. Ask her about invoices.'

  it('a closer one that comes by itself does not take the card', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    expect(read(host, 'knows')[1]).toBe('Leo owns billing. Ask him about invoices.')
    await theirs(w, 'memory::save', { bank: SHOP, text: 'Mira owns billing and invoices. Ask her.' })
    await host.tick(400)
    expect(read(host, 'knows')[1]).toBe('Leo owns billing. Ask him about invoices.')
    await host.select('keep', 1)
    await host.press('remember')
    expect(wrote()).toEqual(['save @', 'supersede s5@4'])
  })

  it('a choice made as the card changes is not taken, and shows it', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', text: 'Leo owns billing until January.' })
    await host.tick(130)
    expect(read(host, 'knows')).toContain('Leo owns billing until January.')
    await host.select('keep', 1)
    expect(host.prop('keep', 'selected')).toBe(0)
    await host.press('remember')
    expect(wrote()).toEqual(['save @'])
  })
})

describe('the widget', () => {
  it('asks nothing until it has looked at all of it', async () => {
    const w = world()
    // Two answers to one question: neither of them is asked about alone, once the two are found.
    const { entities, stated_at } = find(w, SHOP, 's8')
    w.records[SHOP].push(memoryOf('z2', '#472 needs a second review from Mira.', { entities, stated_at }))
    host = await app(w)
    const looks = host as unknown as { _turn: () => void }
    const turn = looks._turn.bind(host)
    const seen = new Set<string>()
    looks._turn = () => {
      turn()
      if (shown(host, 'still-text')) seen.add(read(host, 'still-text')[0])
    }
    await host.mountWidget('still', { params: {} as never, w: 344, h: 120 })
    await host.tick(400)
    expect([...seen]).toEqual(['The warehouse portal has no API. Check it in a browser.'])
  })

  it('Forget it opens the memory: Home cannot ask', async () => {
    await widget(world())
    await host.press('still-no')
    expect(wrote()).toEqual([])
    expect(host.deck.at(-1)).toMatchObject({ name: 'memory', params: { bank: SHOP, id: 's8' } })
  })

  it('the one shown stays, whatever ends sooner', async () => {
    const w = world()
    await widget(w)
    await sooner(w)
    await host.tick(700)
    expect(read(host, 'still-text')).toEqual(['#471 needs a second review from Mira.'])
  })

  it('answered elsewhere, it says so, and nobody confirms another one', async () => {
    const w = world()
    await widget(w)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's8' })
    expect(read(host, 'still-text')).toEqual(['#471 needs a second review from Mira.'])
    expect(read(host, 'news')).toEqual(['Forgotten just now'])
    for (const tag of ['still-yes', 'still-no']) await lands(host, tag)
    expect([wrote(), host.deck.length]).toEqual([[], 0])
    await host.press('got')
    expect(read(host, 'still-text')).toEqual(['The warehouse portal has no API. Check it in a browser.'])
  })
})

describe('two taps are one answer', () => {
  /** Two taps, 100 ms apart, the second on whatever is there then. */
  const twice = async (first: string, second = first) => {
    await host.press(first)
    await host.tick(100)
    await lands(host, second)
    await host.tick(100)
    await lands(host, second)
  }

  it('what runs out', async () => {
    await page('ending')
    await twice('drop')
    expect(wrote()).toEqual(['delete s8@1'])
    // Unhurried, the next one is as good.
    await host.press('drop')
    expect(wrote()).toEqual(['delete s8@1', 'delete s17@1'])
  })

  it('the widget', async () => {
    await widget(world())
    await twice('still-yes')
    expect(wrote()).toEqual(['update s8@1'])
  })

  it('the table, by the button and by the key', async () => {
    const w = world()
    await wide(w)
    await twice(`forget:${YOU}/y4`, `forget:${SHOP}/s3`)
    expect(wrote()).toEqual(['delete y4@1'])
    await host.tick(700)
    await host.shortcut('delete')
    await host.tick(100)
    await host.shortcut('delete')
    expect(wrote()).toEqual(['delete y4@1', 'delete s3@1'])
  })

  for (const [key, first] of [
    ['delete', 'delete y4@1'],
    ['y', 'update y4@1'],
  ]) {
    // How long until it tells it again, how often then, and how many times. The last: let go right after the first.
    for (const [after, every, times] of [
      [660, 33, 90],
      [800, 33, 40],
      [300, 300, 9],
      [500, 500, 6],
      [660, 33, 1],
    ]) {
      it(`the key held down, in an app that tells it again after ${after} ms, ${times} times: ${key}`, async () => {
        const w = world()
        await wide(w)
        await host.tick(200)
        await host.shortcut(key)
        await host.tick(after)
        for (let i = 0; i < times; i++) {
          await host.shortcut(key)
          await host.tick(every)
        }
        await host.tick(800)
        expect(wrote()).toEqual([first])
        await host.tick(1000)
        await host.shortcut(key)
        expect(wrote()).toHaveLength(2)
      })
    }
  }

  it('the key pressed again soon is meant, when no other comes with it', async () => {
    const w = world()
    await wide(w)
    await host.tick(200)
    await host.shortcut('delete')
    await host.tick(700)
    await host.shortcut('delete')
    await host.tick(700)
    expect(wrote()).toEqual(['delete y4@1', 'delete s3@1'])
  })

  it('the key pressed again soon is about what was picked then, and not when it is offline by now', async () => {
    const w = world()
    const again = async () => {
      await host.tick(1000)
      await host.shortcut('delete')
      await host.tick(700)
      await host.shortcut('delete')
    }
    await wide(w)
    await again()
    await host.select('table', `${SHOP}/s7`)
    await host.tick(700)
    expect(wrote()).toEqual(['delete y4@1'])
    expect(read(host, 'pane-text')).toEqual(['Releases leave on Fridays, before 16:00.'])

    await again()
    await host.env({ online: false })
    await host.tick(700)
    expect(wrote()).toEqual(['delete y4@1', 'delete s7@3'])
    // As with any key while it is offline: it does nothing, and says no more than the buttons do.
    expect(host.toasts.map((t) => t.text)).not.toContain('The engine is not connected')
  })

  it('the next one by the keys is the person’s own choice: it is answered at once', async () => {
    const w = world()
    await wide(w)
    await host.shortcut('j')
    await host.shortcut('y')
    expect(wrote()).toEqual(['update s3@1'])
  })

  it('to look at, the last one included', async () => {
    const w = world()
    await page('tidy', w)
    await twice('yes')
    expect(wrote()).toEqual(['supersede s9@1'])
    for (let i = 0; i < 4; i++) await host.press('no')
    expect(shown(host, 'over')).toBe(true)
    await lands(host, 'back-to')
    expect(host.requests.filter((r) => r.method === 'nav.pop')).toEqual([])
  })

  it('a page: Forget, and not back again', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await twice('forget', 'bring-back')
    expect(wrote()).toEqual(['delete s7@3'])
    expect(find(w, SHOP, 's7').invalid_at).toBeDefined()
  })

  it('a page: said again once', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await twice('right')
    expect(host.prop('right', 'loading')).toBe(true)
    expect(wrote()).toEqual(['update s7@3'])
    await host.tick(700)
    expect(host.prop('right', 'loading')).toBe(false)
  })

  it('a page: saved, and not forgotten', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', 'Releases leave on Thursdays.')
    await twice('save', 'forget')
    expect(wrote()).toEqual(['correct s7@3'])
  })

  it('a page: left alone, and not said again', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await twice('leave', 'right')
    expect(wrote()).toEqual([])
  })

  it('new: remembered, and not undone nor closed', async () => {
    await page('new', world(), { bank: SHOP, text: 'The dock closes at noon.' })
    await twice('remember', 'undo')
    for (const tag of ['another', 'done']) await lands(host, tag)
    expect(wrote()).toEqual(['save @'])
    expect(shown(host, 'saved')).toBe(true)
    expect(host.requests.filter((r) => r.method === 'nav.pop')).toEqual([])
  })

  it('one that is back leaves its place to the next, which stays gone', async () => {
    const w = world()
    await page('find', w, { view: 'gone' })
    await twice(`back:${YOU}/x3`, `back:${SHOP}/x8`)
    expect(wrote()).toEqual(['update x3@2'])
  })

  it('two buttons of one memory: the first is the answer', async () => {
    const w = world()
    const held = gate()
    await page('memory', w, { bank: SHOP, id: 's7' })
    w.wait = (fn) => (fn === 'memory::update' ? held.hold : undefined)
    await host.press('right')
    await lands(host, 'forget')
    held.open()
    await host.tick(50)
    expect(wrote()).toEqual(['update s7@3'])
  })

  it('a place picked is moved to once, though the places change their order', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.select('told', 'where')
    await twice('pick:acme/site', 'pick:Any repository')
    expect(called(host, 'memory::move')).toHaveLength(1)
  })
})

describe('answers that cross', () => {
  it('what somebody else wrote while this one was on its way is not taken for ours', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('right')
    await host.tick(700)
    answersOf(w)['memory::update']({ bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' } as never, host)
    await host.press('forget')
    await host.tick(400)
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
    expect(read(host, 'news')).toEqual(['Reworded just now'])
  })
})
