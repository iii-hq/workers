import { describe, expect, it, vi } from 'vitest'
import { createFinder } from './finder'

const at = (row: number, index = 0) => ({ row, index })

function searching(matches: ReturnType<typeof at>[]) {
  const state = { matches, selection: '' }
  const surface = {
    findMatches: vi.fn(() => state.matches),
    revealMatch: vi.fn((_match: object, query: string) => {
      state.selection = query
    }),
    getSelection: () => state.selection,
    clearSelection: vi.fn(() => {
      state.selection = ''
    }),
    clearFindCache: vi.fn(),
  }
  return { state, surface, finder: createFinder(surface) }
}

describe('finding in the terminal', () => {
  it('starts nearest the prompt and goes round in both directions', () => {
    const { surface, finder } = searching([at(1), at(4), at(4, 1)])
    expect(finder.find('x', 'newest')).toEqual({ index: 2, total: 3 })
    expect(surface.revealMatch).toHaveBeenLastCalledWith(at(4, 1), 'x')
    const steps = (['previous', 'previous', 'previous', 'next'] as const).map(
      (step) => finder.find('x', step).index,
    )
    expect(steps).toEqual([1, 0, 2, 0])
  })

  it('goes on from the match shown while output adds and drops others', () => {
    const { state, finder } = searching([at(2), at(5)])
    finder.find('x', 'newest')
    state.matches = [at(2), at(5), at(9)]
    expect(finder.find('x', 'next')).toEqual({ index: 2, total: 3 })
    // The one shown has left the scrollback.
    state.matches = [at(2), at(5), at(12)]
    expect(finder.find('x', 'previous')).toEqual({ index: 1, total: 3 })
    state.matches = [at(1)]
    expect(finder.find('x', 'next')).toEqual({ index: 0, total: 1 })
  })

  it('leaves nothing marked without a match and at the end', () => {
    const { state, surface, finder } = searching([at(1)])
    finder.end()
    expect(surface.clearSelection).not.toHaveBeenCalled()
    finder.find('x', 'newest')
    state.matches = []
    expect(finder.find('xy', 'newest')).toEqual({ index: -1, total: 0 })
    expect(surface.clearSelection).toHaveBeenCalledOnce()
    state.matches = [at(1)]
    finder.find('x', 'newest')
    finder.end()
    expect(surface.clearSelection).toHaveBeenCalledTimes(2)
    expect(surface.clearFindCache).toHaveBeenCalled()
  })

  it('keeps what the person has marked since', () => {
    const { state, surface, finder } = searching([at(1)])
    finder.find('error', 'newest')
    state.selection = 'at main.ts:3'
    finder.end()
    expect(surface.clearSelection).not.toHaveBeenCalled()
    expect(state.selection).toBe('at main.ts:3')
  })
})
