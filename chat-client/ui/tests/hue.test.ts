import { beforeEach, describe, expect, it } from 'vitest'
import { HUES, hueOf, paint } from '../src/hue'

const team = ['ana', 'bia', 'caio', 'dani', 'edu', 'fabi', 'gui', 'helena'].map((name, i) => ({
  name,
  joined_at: `2026-12-0${i + 1}T09:00:00Z`,
}))
const colours = (people: { name: string }[]) => people.map((p) => hueOf(p.name))

beforeEach(() => void paint([]))

describe('the colour of a person', () => {
  it('is the same every time, one of ours, and never the one of the chat', () => {
    for (const name of ['ana', 'bia.costa', 'joão', '👩‍👩‍👧', '']) {
      expect(hueOf(name)).toBe(hueOf(name))
      expect(HUES).toHaveProperty(hueOf(name))
      expect(hueOf(name)).not.toBe('teal')
    }
  })

  it('is nobody else’s while one is free', () => {
    paint(team)
    expect(new Set(colours(team)).size).toBe(team.length)
  })

  it('stays when somebody joins, whatever their name, and in whatever order the people come', () => {
    paint(team)
    const before = colours(team)
    for (const name of ['aaron', 'dani2', 'zoe'])
      expect(paint([{ name, joined_at: '2026-12-20T09:00:00Z' }, ...[...team].reverse()])).toBe(true)
    expect(colours(team)).toEqual(before)
  })

  it('goes around again in a team of more people than colours', () => {
    const many = Array.from({ length: 30 }, (_, i) => ({ name: `p${i}`, joined_at: String(1000 + i) }))
    paint(many)
    const times = new Map<string, number>()
    for (const hue of colours(many)) times.set(hue, (times.get(hue) ?? 0) + 1)
    expect([...times.values()].every((n) => n === 2 || n === 3)).toBe(true)
  })

  it('says whether anything changed', () => {
    expect(paint(team)).toBe(true)
    expect(paint(team)).toBe(false)
  })
})
