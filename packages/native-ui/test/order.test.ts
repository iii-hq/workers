/** Rows that change places are shown in the order of their list, whatever stands around them. */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { TestHost } from '../src/testing/index.mjs'
import { mounted } from './helpers'

let h: TestHost
beforeEach(async () => {
  h = await mounted('order')
})
afterEach(() => {
  const { exceptions, violations } = h
  h.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

/** Sets each list in its turn, in one update. */
const set = (...lists: string[][]) => h.type('set', JSON.stringify(lists))
/** What the host shows, in order: the children of each column, and the page's actions. */
function shown(): Record<string, string[]> {
  const tags = (nodes: { props?: Record<string, unknown> }[] = []) => nodes.map((n) => String(n.props?.testTag))
  const of = (tag: string) => tags(h.find(tag).slots?.children)
  return {
    last: of('last'),
    'one-after': of('one-after'),
    'several-after': of('several-after'),
    pairs: of('pairs'),
    actions: tags(h.tree()?.slots?.actions),
  }
}
function expected(list: string[]): Record<string, string[]> {
  const rows = list.map((id) => `row-${id}`)
  return {
    last: ['head', ...rows],
    'one-after': [...rows, 'tail-1'],
    'several-after': ['head', ...rows, 'tail-1', 'tail-2', 'tail-3'],
    pairs: [...list.flatMap((id) => [`row-${id}`, `under-${id}`]), 'tail-1'],
    actions: rows,
  }
}

describe('two neighbours that swap places', () => {
  const from = ['a', 'b', 'c', 'd', 'e']
  it.each([
    ['at the start', ['b', 'a', 'c', 'd', 'e']],
    ['in the middle', ['a', 'c', 'b', 'd', 'e']],
    ['at the end', ['a', 'b', 'c', 'e', 'd']],
  ])('%s', async (_, to) => {
    await set(from)
    expect(shown()).toEqual(expected(from))
    await set(to)
    expect(shown()).toEqual(expected(to))
  })
  it('are all there is', async () => {
    await set(['a', 'b'])
    await set(['b', 'a'])
    expect(shown()).toEqual(expected(['b', 'a']))
  })
  it('twice in one update, side by side and one after the other', async () => {
    await set(from)
    await set(['b', 'a', 'd', 'c', 'e'])
    expect(shown()).toEqual(expected(['b', 'a', 'd', 'c', 'e']))
    await set(['a', 'b', 'd', 'c', 'e'], ['a', 'b', 'c', 'd', 'e'])
    expect(shown()).toEqual(expected(from))
    await set(['b', 'a', 'c', 'd', 'e'], ['b', 'c', 'a', 'd', 'e'])
    expect(shown()).toEqual(expected(['b', 'c', 'a', 'd', 'e']))
  })
  it('are moved, not made again', async () => {
    await set(from)
    const ids = () => h.find('one-after').slots?.children.map((n) => n.id) ?? []
    const [a, b, ...rest] = ids()
    await set(['b', 'a', 'c', 'd', 'e'])
    expect(ids()).toEqual([b, a, ...rest])
  })
})

/** Numbers from a seed, the same on every machine (mulberry32). */
function numbers(seed: number): () => number {
  let s = seed
  return () => {
    s = (s + 0x6d2b79f5) | 0
    let t = Math.imul(s ^ (s >>> 15), 1 | s)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

it('any change of up to 12 rows is shown as its list says', async () => {
  const seed = Number(process.env.III_NATIVE_UI_ORDER_SEED ?? 20261223)
  const next = numbers(seed)
  const below = (n: number) => Math.floor(next() * n)
  let made = 0
  let list: string[] = []
  const change = (): string[] => {
    const to = [...list]
    const kind = below(5)
    if (kind === 0) for (let i = to.length - 1; i > 0; i--) to.splice(below(i + 1), 0, ...to.splice(i, 1))
    if (kind === 1 && to.length > 1) {
      const i = below(to.length - 1)
      to.splice(i, 2, to[i + 1], to[i])
    }
    if (kind === 2) for (let n = below(3) + 1; n && to.length; n--) to.splice(below(to.length), 1)
    if (kind === 3 || !to.length)
      for (let n = below(4) + 1; n && to.length < 12; n--) to.splice(below(to.length + 1), 0, `${made++}`)
    if (kind === 4 && to.length) {
      const [one] = to.splice(below(to.length), 1)
      to.splice(below(to.length + 1), 0, one)
      if (to.length < 12) to.splice(below(to.length + 1), 0, `${made++}`)
      to.splice(below(to.length), 1)
    }
    return to
  }
  for (let step = 0; step < 300; step++) {
    const before = list
    list = change()
    await set(list)
    expect(shown(), `seed ${seed}, step ${step}: [${before}] became [${list}]`).toEqual(expected(list))
  }
})
