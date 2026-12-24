// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import type { ModelOption } from '@/types/chat'
import {
  arrangeModels,
  loadPinnedModels,
  mergePinnedModels,
  movePinnedModel,
  type PinnedModel,
  pinModel,
  pinnedDefaultModel,
  pinnedModelsFor,
  rememberEffort,
  savePinnedModels,
  toggleStar,
} from './pinned-models'

const KEY = 'iii-chat-favorite-models'
const FORMER_KEY = 'iii-chat-pinned-models'
const OPTIONS: ModelOption[] = [
  { id: 'anthropic::opus', label: 'opus' },
  { id: 'claude-code::opus', label: 'opus' },
  { id: 'openai::gpt-5', label: 'gpt-5' },
]

afterEach(() => localStorage.clear())

describe('the stored favorites', () => {
  it('carries favorites from before they had a harness over, in every harness that offers them', () => {
    const before = [
      { id: 'claude-code::opus', effort: 'high' },
      { id: 'openai::gpt-5', effort: 'default' },
    ]
    localStorage.setItem(FORMER_KEY, JSON.stringify(before))
    const stored = loadPinnedModels()
    expect(pinnedModelsFor(stored, 'iii', OPTIONS)).toEqual(before)
    expect(
      pinnedModelsFor(stored, 'claude-code', [OPTIONS[1]]).map((p) => p.id),
    ).toEqual(['claude-code::opus'])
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

describe('the favorites one picker shows', () => {
  it('tells the same model in two harnesses apart', () => {
    const stored = [
      { id: 'claude-code::opus', effort: 'high', harness: 'claude-code' },
    ]
    expect(pinnedModelsFor(stored, 'iii', OPTIONS)).toEqual([])
    expect(pinnedModelsFor(stored, 'claude-code', OPTIONS)).toEqual(stored)
  })

  it('lists a model once when it is starred with and without a harness', () => {
    const stored = [
      { id: 'openai::gpt-5', effort: 'low' },
      { id: 'openai::gpt-5', effort: 'high', harness: 'iii' },
    ]
    expect(pinnedModelsFor(stored, 'iii', OPTIONS)).toEqual([stored[0]])
  })

  it('keeps the favorites it does not show when it changes the ones it does', () => {
    const away = { id: 'xai::grok', effort: 'default', harness: 'iii' }
    const other = { id: 'claude-code::opus', effort: 'max', harness: 'claude' }
    const a = { id: 'anthropic::opus', effort: 'default', harness: 'iii' }
    const b = { id: 'openai::gpt-5', effort: 'default', harness: 'iii' }
    const stored = [away, a, other, b]
    const shown = pinnedModelsFor(stored, 'iii', OPTIONS)
    expect(shown).toEqual([a, b])
    expect(mergePinnedModels(stored, shown, [b, a])).toEqual([
      away,
      b,
      other,
      a,
    ])
  })
})

describe('star, unstar, move, effort', () => {
  const list = [
    { id: 'a::1', effort: 'default' },
    { id: 'a::2', effort: 'high' },
    { id: 'b::1', effort: 'default' },
  ]
  const ids = (next: { id: string }[]) => next.map((p) => p.id)

  it('stars at the end, or at an index, without doubling', () => {
    const c = { id: 'c::1', effort: 'low' }
    expect(ids(pinModel(list, c))).toEqual(['a::1', 'a::2', 'b::1', 'c::1'])
    expect(ids(pinModel(list, c, 0))).toEqual(['c::1', 'a::1', 'a::2', 'b::1'])
    expect(pinModel(list, { id: 'b::1', effort: 'medium' }, 0)).toEqual([
      { id: 'b::1', effort: 'medium' },
      list[0],
      list[1],
    ])
  })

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

  it('moves', () => {
    expect(ids(movePinnedModel(list, 'b::1', 0))).toEqual([
      'b::1',
      'a::1',
      'a::2',
    ])
    expect(ids(movePinnedModel(list, 'a::1', 99))).toEqual([
      'a::2',
      'b::1',
      'a::1',
    ])
    expect(movePinnedModel(list, 'zz::9', 0)).toEqual(list)
  })

  it('remembers the effort a favorite was last used at', () => {
    expect(rememberEffort(list, 'a::1', 'iii', 'high')[0].effort).toBe('high')
    expect(rememberEffort(list, 'nope::1', 'iii', 'high')).toEqual(list)
  })
})

describe('arranging one harness', () => {
  const entry = (id: string, harness?: string, over = {}) => ({
    id,
    effort: 'default',
    ...(harness ? { harness } : {}),
    ...over,
  })
  const names = (list: PinnedModel[]) =>
    list.map(({ id, harness, off }) =>
      [id, harness, off && 'off'].filter(Boolean).join(' '),
    )

  it('moves nobody else when a new model is dropped in between', () => {
    const stored = [entry('a'), entry('x', 'claude-code'), entry('b')]
    const drop = [entry('d'), entry('a'), entry('b')]
    expect(names(arrangeModels(stored, 'iii', drop))).toEqual([
      'd iii',
      'a',
      'x claude-code',
      'b',
    ])
    // `gone` has no provider now, and `b` no star: neither is in the drop.
    const away = [
      entry('a'),
      entry('b', undefined, { off: 'iii' }),
      entry('gone', 'iii'),
      entry('c'),
    ]
    expect(
      names(arrangeModels(away, 'iii', [entry('c'), entry('d'), entry('a')])),
    ).toEqual(['c', 'd iii', 'b off', 'gone iii', 'a'])
  })

  it('gives a dropped model back the effort it had', () => {
    const stored = [
      entry('a', 'iii'),
      entry('b', 'iii', { effort: 'high', off: 'iii' }),
    ]
    const next = arrangeModels(stored, 'iii', [entry('b'), entry('a')])
    expect(next).toEqual([
      entry('b', 'iii', { effort: 'high' }),
      entry('a', 'iii'),
    ])
  })

  it('puts several new models where they were dropped', () => {
    const drop = ['x', 'a', 'y', 'z', 'b'].map((id) => entry(id))
    const stored = [entry('a'), entry('b')]
    expect(names(arrangeModels(stored, 'iii', drop))).toEqual([
      'x iii',
      'a',
      'y iii',
      'z iii',
      'b',
    ])
    expect(names(arrangeModels([], 'iii', drop.slice(0, 2)))).toEqual([
      'x iii',
      'a iii',
    ])
  })
})
