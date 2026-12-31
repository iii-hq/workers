import { describe, expect, it } from 'vitest'
import { HUES, hueOf } from '../src/hue'

describe('the colour of a person', () => {
  it('is the same every time, one of ours, and never the one of the chat', () => {
    for (const name of ['ana', 'bia.costa', 'joão', '👩‍👩‍👧', '']) {
      expect(hueOf(name)).toBe(hueOf(name))
      expect(HUES).toHaveProperty(hueOf(name))
      expect(hueOf(name)).not.toBe('teal')
    }
  })

  it('differs between most people of a small team', () => {
    const team = ['ana', 'bia', 'caio', 'dani', 'edu', 'fabi', 'gui', 'helena']
    expect(new Set(team.map(hueOf)).size).toBeGreaterThanOrEqual(5)
  })
})
