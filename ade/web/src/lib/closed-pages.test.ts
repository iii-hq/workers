import { expect, it } from 'vitest'
import {
  type ClosedPages,
  pagesElsewhere,
  parseClosedPages,
  withClosedPages,
  withPageBack,
  withPagesClosed,
} from './closed-pages'

it('reads and writes its own key, and passes over what is damaged', () => {
  const closed: ClosedPages = { a: ['ext:ide', 'traces'] }
  const layout = withClosedPages({ tabs: [], other: 1 }, closed)
  expect(layout).toMatchObject({ tabs: [], other: 1 })
  expect(parseClosedPages(layout)).toEqual(closed)
  for (const damaged of [undefined, null, [], 'x', { a: 'ext:ide' }, { a: [5] }])
    expect(parseClosedPages({ chatClosedPages: damaged })).toEqual({})
})

it('keeps the chats closed last', () => {
  const many = Object.fromEntries(
    Array.from({ length: 301 }, (_, index) => [`c${index}`, ['traces']]),
  ) as ClosedPages
  const again = withPagesClosed(many, 'c0', ['ext:ide'])
  const kept = parseClosedPages(withClosedPages({}, again))
  expect(Object.keys(kept)).toHaveLength(300)
  expect(kept.c0).toEqual(['traces', 'ext:ide'])
  expect(kept.c1).toBeUndefined()
})

it('is the same object while nothing changes', () => {
  const closed: ClosedPages = { a: ['traces'] }
  expect(withPagesClosed(closed, 'a', ['traces'])).toBe(closed)
  expect(withPageBack(closed, 'a', 'ext:ide')).toBe(closed)
  expect(withPageBack(closed, 'b', 'traces')).toBe(closed)
})

it('names only who still has the page, the one started first, however deep', () => {
  const since: Record<string, [string, number]> = {
    late: ['root', 3],
    sub: ['root', 1],
    deep: ['sub', 2],
  }
  const partOf = (id: string) =>
    since[id] && { parent: since[id][0], since: since[id][1] }
  const has = (screen: 'ext:ide' | 'traces') => ({
    at: 1,
    panels: [{ id: screen, screen, size: 0.5, side: 'right' as const }],
  })
  const panels = { late: has('ext:ide'), deep: has('ext:ide'), other: has('traces') }
  const closed: ClosedPages = { root: ['ext:ide', 'traces'] }
  expect(pagesElsewhere('root', closed, panels, partOf)).toEqual([
    { page: 'ext:ide', owner: 'deep' },
  ])
  expect(pagesElsewhere('late', closed, panels, partOf)).toEqual([])
})
