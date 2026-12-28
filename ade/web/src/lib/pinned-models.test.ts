// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import {
  listedIn,
  loadPinnedModels,
  type PinnedModel,
  pinnedDefaultModel,
  rememberEffort,
  savePinnedModels,
  toggleStar,
} from './pinned-models'

const KEY = 'iii-chat-favorite-models'
const FORMER_KEY = 'iii-chat-pinned-models'

afterEach(() => localStorage.clear())

describe('the stored favorites', () => {
  it('carries favorites from before they had a harness over, in every harness', () => {
    const before = [
      { id: 'claude-code::opus', effort: 'high' },
      { id: 'openai::gpt-5', effort: 'default' },
    ]
    localStorage.setItem(FORMER_KEY, JSON.stringify(before))
    const stored = loadPinnedModels()
    expect(listedIn(stored, 'iii')).toEqual(before)
    expect(listedIn(stored, 'claude-code')).toEqual(before)
  })

  it('keeps its list when a tab on the version before saves its own', () => {
    const both = ['iii', 'claude-code'].map((harness) => ({
      id: 'claude-code::opus',
      effort: 'high',
      harness,
    }))
    savePinnedModels(both)
    // That version knows a model once, and nothing of harnesses.
    localStorage.setItem(
      FORMER_KEY,
      JSON.stringify([{ id: 'claude-code::opus', effort: 'low' }]),
    )
    expect(loadPinnedModels()).toEqual(both)
    // The last star taken away is a list too: the former one is not back.
    savePinnedModels([])
    expect(loadPinnedModels()).toEqual([])
  })

  it('has no limit', () => {
    const many = Array.from({ length: 30 }, (_, n) => ({
      id: `openai::m${n}`,
      effort: 'default',
      harness: 'iii',
    }))
    savePinnedModels(many)
    expect(loadPinnedModels()).toEqual(many)
  })

  it('is empty before the first star, and for a value it cannot read', () => {
    expect(loadPinnedModels()).toEqual([])
    localStorage.setItem(KEY, '{broken')
    expect(loadPinnedModels()).toEqual([])
    localStorage.setItem(KEY, '[{"id":"a::1"},7,{"id":"a::2","effort":"low"}]')
    expect(loadPinnedModels()).toEqual([{ id: 'a::2', effort: 'low' }])
  })

  it("starts a new chat on iii's first favorite, not another harness's", () => {
    savePinnedModels([
      { id: 'claude-code::opus', effort: 'high', harness: 'claude-code' },
      { id: 'openai::gpt-5', effort: 'low', harness: 'iii' },
    ])
    expect(pinnedDefaultModel()?.id).toBe('openai::gpt-5')
  })
})

describe('the favorites of one harness', () => {
  it('tells the same model in two harnesses apart', () => {
    const stored = [
      { id: 'claude-code::opus', effort: 'high', harness: 'claude-code' },
    ]
    expect(listedIn(stored, 'iii')).toEqual([])
    expect(listedIn(stored, 'claude-code')).toEqual(stored)
  })

  it('lists a model once when it is starred with and without a harness', () => {
    const stored = [
      { id: 'openai::gpt-5', effort: 'low' },
      { id: 'openai::gpt-5', effort: 'high', harness: 'iii' },
    ]
    expect(listedIn(stored, 'iii')).toEqual([stored[0]])
  })
})

describe('star, unstar, effort', () => {
  const list = [
    { id: 'a::1', effort: 'default' },
    { id: 'a::2', effort: 'high' },
    { id: 'b::1', effort: 'default' },
  ]
  const ids = (next: { id: string }[]) => next.map((p) => p.id)

  const starred = (next: PinnedModel[]) => ids(next.filter((p) => !p.off))

  it('takes a star away, and gives it back as the favorite it was', () => {
    const off = toggleStar(list, 'a::2', 'iii', 'low')
    expect(starred(off)).toEqual(['a::1', 'b::1'])
    expect(toggleStar(off, 'a::2', 'iii', 'low')).toEqual(list)
    expect(toggleStar(list, 'c::1', 'iii', 'low').at(-1)).toEqual({
      id: 'c::1',
      effort: 'low',
      harness: 'iii',
    })
  })

  it('leaves each harness its own when one starred a shared model for itself', () => {
    const shared = [{ id: 'a::1', effort: 'high' }]
    const off = toggleStar(shared, 'a::1', 'claude-code', 'low')
    const own = toggleStar(off, 'a::1', 'iii', 'low')
    // What iii uses it at is not what Claude Code does.
    const used = rememberEffort(own, 'a::1', 'iii', 'max')
    expect(toggleStar(used, 'a::1', 'claude-code', 'low')).toEqual([
      { id: 'a::1', effort: 'high', harness: 'claude-code' },
      { id: 'a::1', effort: 'max', harness: 'iii' },
    ])
  })

  it('remembers the effort a favorite was last used at', () => {
    expect(rememberEffort(list, 'a::1', 'iii', 'high')[0].effort).toBe('high')
    expect(rememberEffort(list, 'nope::1', 'iii', 'high')).toEqual(list)
  })

  it('never keeps a level that goes on for days: a favorite starts chats', () => {
    expect(rememberEffort(list, 'a::1', 'iii', 'persistent')).toEqual(list)
    expect(toggleStar([], 'a::1', 'iii', 'persistent')[0].effort).toBe(
      'default',
    )
    localStorage.setItem(
      'iii-chat-favorite-models',
      JSON.stringify([{ id: 'a::1', effort: 'persistent' }]),
    )
    expect(loadPinnedModels()).toEqual([{ id: 'a::1', effort: 'default' }])
  })
})
