import { describe, expect, it, vi } from 'vitest'
import { answer, isAnswered, parsePageView } from './kept-view'

describe('parsePageView', () => {
  it('comes back with what it was left with', () => {
    const left = { view: 'tasks', query: 'nightly', status: 'ending' }
    expect(parsePageView(JSON.parse(JSON.stringify(left)))).toEqual(left)
  })

  it('starts afresh from nothing, or from what it cannot use', () => {
    for (const kept of [null, 'x', 3, [], {}, { view: 'gone', query: 5, status: 'late' }])
      expect(parsePageView(kept)).toEqual({ view: 'saved', query: '', status: 'all' })
  })
})

it('counts a request once, and an older one not after it', async () => {
  expect(isAnswered(1)).toBe(false)
  answer(7)
  answer(5)
  expect([6, 7, 8].map(isAnswered)).toEqual([true, true, false])
  // An update of the worker loads the page's script again.
  vi.resetModules()
  const again = await import('./kept-view')
  expect(again.isAnswered(7)).toBe(true)
})
