/** The table of who is where, by itself: what the pages make of it is in who.test.ts and walks.test.ts. */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Memory } from '../src/model/api'
import type { Begun, Who } from '../src/who'

/** `key` as `bank/id`; `first`: the day it was learnt, which is what tells it from another one under that key. */
const one = (key: string, first: number, more: Partial<Memory> = {}): Memory => {
  const [bank, id] = key.split('/')
  return { key, bank, id, first, revision: 0, written: first, gone: null, into: '', text: key, ...more } as Memory
}
const gone = (m: Memory, at: number, into = ''): Memory => ({
  ...m,
  gone: at,
  written: at,
  into,
  revision: m.revision + 1,
})

let who: typeof import('../src/who')
let begun: Begun[]
beforeEach(async () => {
  vi.resetModules()
  who = await import('../src/who')
  begun = []
  who.followsWords(
    () => begun,
    () => undefined,
  )
})
/** What is told now, and what left just before, as a reading leaves it. */
const reads = (now: number, told: Memory[], left: Memory[] = []) => {
  const by: Record<string, Memory[]> = {}
  for (const m of told) (by[m.bank] ??= []).push(m)
  who.setByBank(by)
  who.setLately((all) => new Map([...all, ...left.map((m) => [m.key, m] as const)]))
  who.settle(now)
}
const words = (...of: [Who, Memory][]) => {
  begun = of.map(([who, from]) => ({ who, from }))
}

describe('one in hand', () => {
  it('that was found elsewhere is not the one read here under its key', () => {
    const [here, found] = [one('a/k', 1), one('a/k', 2)]
    reads(10, [here])
    const name = who.whoOf(found)
    expect(who.whatIs(name)).toBe(found)
    expect([who.isIt(name, found), who.isIt(name, here)]).toEqual([true, false])
    expect(who.whoOf(here)).not.toBe(name)
  })

  it('is told of only while it is', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const name = who.whoOf(m)
    expect(who.toldOf(name)).toBe(m)
    const left = gone(m, 20)
    reads(20, [], [left])
    expect([who.whatIs(name), who.toldOf(name)]).toEqual([left, null])
  })

  it('that left with no word of how went when that was read first', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const name = who.whoOf(m)
    reads(20, [])
    reads(30, [])
    expect(who.whatIs(name)?.gone).toBe(20)
  })

  it('that left before anything had it in hand is found by its key', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const left = gone(m, 20)
    reads(20, [], [left])
    expect(who.whoAt('a/k')).not.toBe('')
    expect(who.whatIs(who.whoAt('a/k'))).toBe(left)
    expect(who.whoAt('a/never')).toBe('')
  })
})

describe('one that goes on', () => {
  it('to where it was read already has the one name, whichever is asked', () => {
    const [m, there] = [one('a/k', 1), one('b/k', 1)]
    reads(10, [m, there])
    const [mine, its] = [who.whoOf(m), who.whoOf(there)]
    expect(who.isSame(mine, its)).toBe(false)
    reads(20, [there], [gone(m, 20)])
    who.goes(mine, there)
    expect(who.isSame(mine, its)).toBe(true)
    // From here on they go together.
    const after = one('b/n', 1, { written: 30 })
    reads(30, [after], [gone(there, 30, 'n')])
    who.goes(its, after)
    expect([who.whatIs(mine), who.whatIs(its)]).toEqual([after, after])
  })

  it('to one with words of its own, with words too: each keeps its own, for as long as both have them', () => {
    const [m, there] = [one('a/k', 1), one('a/n', 1)]
    reads(10, [m, there])
    const [mine, its] = [who.whoOf(m), who.whoOf(there)]
    words([mine, m], [its, there])
    // Forgotten elsewhere, and here the other one is given its words.
    reads(20, [m], [gone(there, 20)])
    const after = one('a/n', 1, { revision: 2, written: 30 })
    reads(30, [after], [gone(m, 30, 'n')])
    who.goes(mine, after)
    for (const now of [40, 50]) {
      expect(who.whatIs(mine)).toBe(after)
      expect(who.whatIs(its)).toMatchObject({ text: 'a/n', gone: 30, into: 'n' })
      expect(who.stillGone([]).map((m) => m.key)).toEqual([who.whatIs(its)?.key])
      reads(now, [after])
    }
    // Those saved, or left, the others are the memory's.
    words([its, there])
    reads(60, [after])
    expect([who.whatIs(its), who.isSame(mine, its)]).toEqual([after, true])
  })

  it('to where another one went on from is not that one, though both were learnt in one moment', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const its = who.whoOf(m)
    const [after, twin] = [one('a/n', 1, { written: 20 }), one('b/k', 1, { written: 20 })]
    reads(20, [after, twin], [gone(m, 20, 'n')])
    who.goes(its, after)
    const mine = who.whoOf(twin)
    const here = one('a/k', 1, { revision: 2, written: 30 })
    reads(30, [after, here], [gone(twin, 30)])
    who.goes(mine, here)
    expect([who.whatIs(its), who.whatIs(mine), who.isSame(its, mine)]).toEqual([after, here, false])
  })

  it('is not in the way of the one that had its old key after it', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const mine = who.whoOf(m)
    const after = one('a/n', 1, { written: 20 })
    reads(20, [after], [gone(m, 20, 'n')])
    who.goes(mine, after)
    expect(who.memory('a/k')).toBe(after)
    // The sentence told anew, and that one forgotten.
    const anew = one('a/k', 30, { revision: 2 })
    reads(30, [after, anew])
    const left = gone(anew, 40)
    reads(40, [after], [left])
    expect(who.memory('a/k')).toBe(null)
    expect(who.whatIs(who.whoAt('a/k'))).toBe(left)
    expect(who.stillGone([left])).toEqual([left])
  })
})

describe('one that the person went on from, with another that took its place', () => {
  it('is not told any more, wherever it had been', () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const name = who.whoOf(m)
    const [left, there] = [gone(m, 20), one('b/k', 1, { written: 20 })]
    reads(20, [there], [left])
    who.goes(name, there)
    expect([who.memory('a/k'), who.stillGone([left])]).toEqual([there, []])
    // Another one takes its place, and the person goes on with that.
    const [over, by] = [gone(there, 30, 'n'), one('b/n', 30)]
    reads(30, [by], [over])
    who.goes(name, by)
    expect(who.whatIs(name)).toBe(by)
    expect([who.memory('a/k'), who.memory('b/k')]).toEqual([null, null])
    expect(who.stillGone([left, over])).toEqual([left, over])
  })
})

describe('one whose key is another memory’s now', () => {
  const start = () => {
    const m = one('a/k', 1)
    reads(10, [m])
    const mine = who.whoOf(m)
    words([mine, m])
    return { m, mine }
  }

  it('is with the new words it was given in the same step', () => {
    const { mine } = start()
    const after = one('a/n', 1, { written: 20 })
    reads(30, [after, one('a/k', 2, { written: 30 })])
    expect(who.whatIs(mine)).toBe(after)
  })

  it('is not the one that was told beside it all along, though both were learnt in one moment', () => {
    const m = one('a/k', 1)
    const twin = one('a/n', 1)
    reads(10, [m, twin])
    const mine = who.whoOf(m)
    words([mine, m])
    reads(30, [twin, one('a/k', 2, { written: 30 })])
    expect(who.whatIs(mine)).toMatchObject({ text: 'a/k', gone: 30 })
    // Written since: that is no word of it either.
    reads(40, [{ ...twin, revision: 1, written: 40 }, one('a/k', 2, { written: 30 })])
    expect(who.whatIs(mine)).toMatchObject({ text: 'a/k', gone: 30 })
  })

  it('with two that came and could be it, is neither', () => {
    const { mine } = start()
    reads(30, [one('a/n', 1, { written: 20 }), one('a/o', 1, { written: 20 }), one('a/k', 2, { written: 30 })])
    expect(who.whatIs(mine)).toMatchObject({ text: 'a/k', gone: 30 })
  })

  it('does not go over the words of the one that came back beside it', () => {
    const [m, there] = [one('a/k', 1), one('a/n', 1)]
    reads(10, [m, there])
    const [mine, its] = [who.whoOf(m), who.whoOf(there)]
    words([mine, m], [its, there])
    reads(20, [m], [gone(there, 20)])
    const back = { ...there, revision: 2, written: 30 }
    reads(30, [back, one('a/k', 2, { written: 30 })])
    expect(who.whatIs(its)).toBe(back)
    expect(who.whatIs(mine)).toMatchObject({ text: 'a/k', gone: 30 })
  })

  it('has its key again when that one goes', () => {
    const { m, mine } = start()
    reads(30, [one('a/k', 2, { written: 30 })])
    expect(who.isAside(who.whatIs(mine) as Memory)).toBe(true)
    const back = { ...m, revision: 3, written: 40 }
    reads(40, [back])
    expect(who.whatIs(mine)).toBe(back)
    expect(who.whoOf(back)).toBe(mine)
  })

  it('is told that one says the same, whatever the case and the space, for as long as it does', () => {
    const { mine } = start()
    const by = { ...one('a/k', 2, { written: 30 }), text: 'A/K ' }
    reads(30, [by])
    const aside = who.whatIs(mine) as Memory
    expect(who.saysTheSame(by, aside)).toBe(true)
    expect(who.saysTheSame({ ...by, text: 'other words' }, aside)).toBe(false)
    expect(who.saysTheSame(null, aside)).toBe(false)
    // The words a person gave it, and took back in place, are its own.
    expect(who.saysTheSame(one('a/n', 1), { ...gone(one('a/k', 1), 20, 'n'), text: 'a/n' })).toBe(false)
  })
})

describe('what is not told any more', () => {
  it('has none that is told again, whatever the list of a bank still says', () => {
    const m = one('a/k', 1)
    const left = gone(m, 20)
    reads(20, [], [left])
    expect(who.stillGone([left])).toEqual([left])
    reads(30, [{ ...m, revision: 2, written: 30 }])
    expect(who.stillGone([left])).toEqual([])
  })
})
