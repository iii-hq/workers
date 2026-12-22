/**
 * A step longer than 250 ms ends the app, and a phone takes several times what
 * a computer does. So nothing here grows with the number of memories: each
 * step does a part, and the test counts the work of each, not its time.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { readList } from '../src/model/api'
import { searching } from '../src/model/find'
import { descending } from '../src/model/order'
import { fitting, tallied } from '../src/model/sweep'
import { UTC } from '../src/model/time'
import { closest, WEEK } from '../src/model/words'
import { bySlices, nextStep } from '../src/slices'
import { NOW, SHOP } from './data'
import { app, elsewhere, read, type World } from './fake'
import { counting, cyrillic, long, many, type Step, thing, tickets, word } from './worlds'

/** Of `Step.work`, what takes some 40 ms of a computer; and letters of answers, some 30. */
const WORK = 50
const LETTERS = 700_000

let host = null as unknown as TestHost
afterEach(() => {
  if (!host) return
  const { exceptions, violations } = host
  host.dispose()
  host = null as unknown as TestHost
  expect([exceptions, violations]).toEqual([[], []])
})

/** When each stops being told, as the worker says it. */
const untilIn = (w: World) =>
  Object.fromEntries(
    Object.values(w.records)
      .flat()
      .map((m) => [m.id, Number(m.stated_at) + WEEK]),
  )

async function costs(w: World, wide: boolean, acts: Record<string, () => Promise<unknown>>): Promise<Step[]> {
  host = await app(w, {
    env: { windowClass: wide ? 'wide' : 'compact', width: wide ? 1440 : 390, height: 900 },
    stepBudgetMs: 60_000,
  } as never)
  const { steps, doing } = counting(host)
  for (const [what, act] of Object.entries(acts)) {
    doing(what)
    await act()
    await host.tick(1500)
  }
  return steps
}
const heavy = (steps: readonly Step[]) => steps.filter((s) => s.work > WORK || s.letters > LETTERS)

const phone = {
  'the book': () => host.mount('root'),
  'its week': () => host.mount('week'),
  'what is worth a look': () => host.mount('tidy'),
  'what runs out': () => host.mount('ending'),
  Find: () => host.mount('find'),
  'a letter': () => host.type('search', 't'),
  'a phrase': () => host.type('search', 'the number'),
  'another word': () => host.type('search', 'the number 12'),
  'no word': () => host.type('search', ''),
  'one of them': () => host.mount('memory', { bank: SHOP, id: 'b7' }),
  'that is right': () => host.press('right'),
  'a new one': () => host.mount('new'),
  'its words': () => host.type('text', `The ${thing(12)} waits for the photo, and ${word(1200)} for ${word(1201)}.`),
}
const wide = {
  'the table': () => host.mount('root'),
  'a phrase': () => host.type('wide-find', 'the number'),
  'another order': () => host.sort('table', 'said'),
  'no word': () => host.type('wide-find', ''),
  'the first order': () => host.sort('table', 'last'),
  'what it learnt': () => host.select('view', 1),
  'its five weeks': () => host.select('span', 2),
}

describe('a slice at a time', () => {
  const known = readList({ memories: Object.values(many(6000, 110, cyrillic).records).flat() }, SHOP).memories

  it('a search stops every few hundred of them, with the first ones it found first', () => {
    const slices = [...searching('number', known)]
    expect(slices.length).toBeGreaterThan(20)
    expect(slices[0].length).toBeGreaterThan(0)
    // Their letters are read by now: the same words take fewer.
    const again = searching('number', known)
    const parts: number[] = []
    let last = again.next()
    for (; !last.done; last = again.next()) parts.push(last.value.length)
    expect(parts.length).toBeLessThan(slices.length / 2)
    expect(parts).toEqual([...parts].sort((a, b) => a - b))
    expect(last.value).toEqual(known.filter((m) => m.text.includes('number')))
  })

  it('what it knows is compared with what is typed a part at a time', () => {
    const parts = [...closest(`The ${thing(12)} number 12 waits for the photo of ${word(1200)}`, known)]
    expect(parts.length).toBeGreaterThan(20)
  })

  it('other words drop the slices that were to come, and what the person waits for goes first', async () => {
    const done: string[] = []
    function* work(name: string, parts: number): Generator<number, string> {
      for (let i = 0; i < parts; i++) {
        done.push(name)
        yield i
      }
      return name
    }
    const ends: string[] = []
    const on = (part: string | number, end: boolean) => {
      if (end) ends.push(String(part))
    }
    bySlices(work('tidy', 2), on)
    const drop = bySlices(work('first words', 50), on, true)
    await nextStep()
    await nextStep()
    drop()
    const had = done.length
    bySlices(work('other words', 2), on, true)
    while (ends.length < 2) await nextStep()
    expect(new Set(done.slice(0, had))).toEqual(new Set(['first words']))
    expect(done.slice(had)).toEqual(['other words', 'other words', 'tidy', 'tidy'])
    expect(ends).toEqual(['other words', 'tidy'])
  })

  it('what is on the page is of the last words typed', async () => {
    host = await app(many(6000, 60, cyrillic), {
      env: { windowClass: 'compact', width: 390, height: 900 },
      stepBudgetMs: 60_000,
    } as never)
    await host.mount('find')
    await Promise.all([host.type('search', 'number 1234'), host.type('search', 'number 2345')])
    await host.tick(1500)
    expect(read(host, 'label')).toEqual(['1 FOUND'])
    expect(read(host, 'found').join(' ')).toContain('2345')
  })
})

describe('one more letter, one more change', () => {
  /** How many steps each took: a slice is as many letters read, or looked through, as fit in one. */
  const slices = (steps: readonly Step[], what: string) => steps.filter((s) => s.what === `${what}: timers`).length

  for (const wide of [false, true]) {
    it(`a further letter reads no text again, ${wide ? 'in a wide window' : 'on a phone'}`, async () => {
      const type = (text: string) => () => host.type(wide ? 'wide-find' : 'search', text)
      const steps = await costs(many(4000, 110, cyrillic), wide, {
        page: () => host.mount(wide ? 'root' : 'find'),
        'the first': type('n'),
        'the second': type('nu'),
      })
      expect(slices(steps, 'the first')).toBeGreaterThan(100)
      expect(slices(steps, 'the second')).toBeLessThan(slices(steps, 'the first') / 4)
    })
  }

  /** Of one change made elsewhere: its own words come, and no step goes over all there is more than once or twice. */
  const [ONE, ITS] = [35, 20_000]
  const again = (w: World, id: string) => () => elsewhere(host, w, 'memory::update', { bank: SHOP, id, again: true })
  const ones = (steps: readonly Step[]) =>
    steps.filter((s) => s.what.startsWith('one') && (s.work > ONE || s.letters > ITS))

  it('one that somebody else changes reads and draws little, on a phone', async () => {
    const w = many(6000)
    const steps = await costs(w, false, {
      'the book': () => host.mount('root'),
      'one, in the book': again(w, 'b7'),
      Find: () => host.mount('find'),
      'one, in Find': again(w, 'b8'),
      'its week': () => host.mount('week'),
      'one, in the week': again(w, 'b10'),
      'one more, new': () => elsewhere(host, w, 'memory::save', { bank: SHOP, text: 'Ana drinks tea.' }),
    })
    expect(ones(steps)).toEqual([])
    expect(read(host, 'days').join(' ')).toContain('Ana drinks tea.')
  })

  it('one that somebody else changes reads and draws little, in a wide window', async () => {
    const w = many(6000)
    const steps = await costs(w, true, {
      'the table': () => host.mount('root'),
      'one, in the table': again(w, 'b7'),
      'one less': () => elsewhere(host, w, 'memory::delete', { bank: SHOP, id: 'b8' }),
      'what it learnt': () => host.select('view', 1),
      'its five weeks': () => host.select('span', 2),
      'one, in the weeks': again(w, 'b10'),
    })
    expect(ones(steps)).toEqual([])
  })
})

describe('the largest first', () => {
  it('is what a sort says, the same ones as they were', () => {
    const all = Array.from({ length: 5000 }, (_, i) => ({ i, at: NOW - ((i * 7919) % 977) * 3_600_000 }))
    expect(descending(all, (x) => x.at)).toEqual([...all].sort((a, b) => b.at - a.at))
    expect(descending(all, (x) => -x.at)).toEqual([...all].sort((a, b) => a.at - b.at))
    expect(descending([], () => 1)).toEqual([])
  })
})

describe('the sums over the table', () => {
  it('are what each kind takes', () => {
    const w = tickets(500)
    const all = readList({ memories: Object.values(w.records).flat(), until: untilIn(w) }, SHOP).memories
    const learnt = new Map(all.slice(0, 200).map((m) => [m.key, m.first]))
    const at = { clock: UTC, now: NOW }
    const n = tallied(all, at, learnt)
    for (const id of ['new', 'note', 'once', 'ending'] as const) {
      const is = fitting(id, at)
      expect([id, n[id]]).toEqual([id, all.filter((m) => is(m, learnt.get(m.key) ?? 0)).length])
    }
    expect(n.new).toBeGreaterThan(0)
    expect(n.ending).toBeGreaterThan(0)
  })
})

describe('no step does it all', () => {
  const worlds: Record<string, () => World> = {
    'six thousand': () => many(6000),
    'six thousand long ones': () => many(6000, 110),
    'six thousand in another alphabet': () => many(6000, 60, cyrillic),
    'six thousand that run out': () => tickets(6000),
  }
  for (const [name, w] of Object.entries(worlds)) {
    it(`${name}, on a phone`, async () => {
      expect(heavy(await costs(w(), false, phone))).toEqual([])
    })
    it(`${name}, in a wide window`, async () => {
      expect(heavy(await costs(w(), true, wide))).toEqual([])
    })
  }

  it('as long as they can be', async () => {
    const { 'that is right': _, 'one of them': __, ...pages } = phone
    const one = () => host.mount('memory', { bank: SHOP, id: 'l7' })
    expect(heavy(await costs(long(), false, { ...pages, one }))).toEqual([])
  })
})
