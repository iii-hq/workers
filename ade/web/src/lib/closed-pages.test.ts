import { expect, it } from 'vitest'
import {
  type ClosedPages,
  pagesElsewhere,
  parseClosedPages,
  withClosedPages,
  withPageBack,
  withPagesClosed,
} from './closed-pages'

const of = (at: number, ...pages: ClosedPages[string]['pages']) => ({
  at,
  pages,
})

it('reads and writes its own key, and passes over what is damaged', () => {
  const closed: ClosedPages = { a: of(5, 'ext:ide', 'traces') }
  const layout = withClosedPages({ tabs: [], other: 1 }, closed)
  expect(layout).toMatchObject({ tabs: [], other: 1 })
  expect(parseClosedPages(layout)).toEqual(closed)
  for (const damaged of [
    undefined,
    null,
    [],
    'x',
    { a: null },
    { a: ['ext:ide'] },
    { a: { at: 1, pages: [5] } },
  ])
    expect(parseClosedPages({ chatClosedPages: damaged })).toEqual({})
})

it('keeps the chats where something was closed last', () => {
  const many: ClosedPages = Object.fromEntries(
    Array.from({ length: 301 }, (_, at) => [`c${at}`, of(at, 'traces')]),
  )
  const again = withPagesClosed(many, 'c0', ['ext:ide'], () => 1_000)
  const kept = parseClosedPages(withClosedPages({}, again))
  expect(Object.keys(kept)).toHaveLength(300)
  expect(kept.c0).toEqual(of(1_000, 'traces', 'ext:ide'))
  expect(kept.c1).toBeUndefined()
})

it('is the same object while nothing changes', () => {
  const closed: ClosedPages = { a: of(1, 'traces') }
  expect(withPagesClosed(closed, 'a', ['traces'])).toBe(closed)
  expect(withPageBack(closed, 'a', 'ext:ide')).toBe(closed)
  expect(withPageBack(closed, 'b', 'traces')).toBe(closed)
  expect(withPageBack(closed, 'a', 'traces')).toEqual({})
})

it('names who still has the page, where bringing it back would show it', () => {
  const since: Record<string, number> = { late: 3, sub: 1, deep: 2 }
  const partOf = (id: string) =>
    id in since ? { parent: 'root', since: since[id] } : undefined
  const besideOf = (id: string) => (id in since ? 'root' : undefined)
  const has = (screen: 'ext:ide' | 'traces') => ({
    at: 1,
    panels: [{ id: screen, screen, size: 0.5, side: 'right' as const }],
  })
  const panels = {
    late: has('ext:ide'),
    deep: has('ext:ide'),
    other: has('traces'),
  }
  const closed: ClosedPages = { root: of(1, 'ext:ide', 'traces') }
  expect(pagesElsewhere('root', closed, panels, besideOf, partOf)).toEqual([
    { page: 'ext:ide', owner: 'deep' },
  ])
  // The chat has its own copy, or the sub-agent stands in a column of its own.
  const own = { ...panels, root: has('ext:ide') }
  expect(pagesElsewhere('root', closed, own, besideOf, partOf)).toEqual([])
  expect(pagesElsewhere('root', closed, panels, (id) => id, partOf)).toEqual([])
})
