import { describe, expect, it } from 'vitest'
import { levelChoices, levelFor, levelLabel, levelsOf } from '../src/page/thinking-levels'

// `warp` is a level nobody knows. Prevents: a list of levels here, which hides
// each new one until a release.
const row = {
  id: 'm',
  option_descriptors: [
    { id: 'fastMode', type: 'boolean' },
    {
      id: 'effort',
      role: 'reasoning',
      options: [
        { id: 'default', label: 'Default' },
        { id: 'low', label: 'Low' },
        { id: 'warp', label: 'Warp', description: 'Goes on by itself' },
      ],
    },
  ],
}

describe('the levels Generate can run at', () => {
  it('are the model’s own, in its order and words', () => {
    expect(levelChoices(levelsOf(row))).toEqual([
      { value: 'default', label: 'Model default', detail: 'No reasoning override' },
      { value: 'low', label: 'Low', detail: 'Quick, enough for most diffs' },
      { value: 'warp', label: 'Warp', detail: 'Goes on by itself' },
    ])
    expect(levelLabel('warp', levelsOf(row))).toBe('Warp')
  })

  it('are only the default for a model without any', () => {
    expect(levelChoices(levelsOf({ option_descriptors: [] })).map((level) => level.value)).toEqual(['default'])
  })

  it('are the shared words where an older router says nothing', () => {
    const values = levelChoices(levelsOf({ id: 'm' })).map((level) => level.value)
    expect(values).toEqual(['default', 'minimal', 'low', 'medium', 'high', 'xhigh'])
    expect(levelLabel('xhigh', null)).toBe('Extra high')
  })

  it('leave a level behind that the next model does not have', () => {
    expect(levelFor('high', levelsOf(row))).toBe('default')
    expect(levelFor('warp', levelsOf(row))).toBe('warp')
    // Prevents: a pick made before the list is read taking the level away.
    expect(levelFor('warp', undefined)).toBe('warp')
  })
})
