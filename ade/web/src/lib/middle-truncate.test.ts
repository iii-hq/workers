import { describe, expect, it } from 'vitest'
import { middleTruncatePath } from './middle-truncate'

/** One unit per character, so a width is a character count. */
const within = (max: number) => (text: string) => text.length <= max

const PATH = '~/iii/projects/test-machines/iii-activity-monitor'

describe('middleTruncatePath', () => {
  it('leaves a path that fits alone', () => {
    expect(middleTruncatePath(PATH, within(PATH.length))).toBe(PATH)
  })

  it('drops the middle, keeping the start and the whole final folder', () => {
    const shown = middleTruncatePath(PATH, within(43))
    expect(shown).toBe('~/iii/projects/tes…nes/iii-activity-monitor')
    expect(shown.length).toBeLessThanOrEqual(43)
  })

  it('uses all the room it has', () => {
    for (let width = 22; width < PATH.length; width++) {
      const shown = middleTruncatePath(PATH, within(width))
      expect(shown.length).toBe(width)
      expect(shown.endsWith('/iii-activity-monitor')).toBe(true)
      expect(shown.startsWith('~')).toBe(width > 22)
    }
  })

  it('never cuts the final folder name', () => {
    expect(middleTruncatePath(PATH, within(5))).toBe('…/iii-activity-monitor')
    expect(middleTruncatePath('/Users/arihant/', within(4))).toBe('…/arihant')
    expect(middleTruncatePath('repos', within(2))).toBe('repos')
  })
})
