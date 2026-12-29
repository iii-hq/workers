import { describe, expect, it } from 'vitest'
import { acrossTo, downTo, withinEdges } from './picker-line'

const commands = (path: string) => path.replace(/[^A-Z]/g, '')
const from = { start: 10, end: 60, y: 100 }

describe('the line', () => {
  it('turns in the gap before the next column and stops short of its text', () => {
    expect(acrossTo(from, { start: 100, end: 140, y: 40 })).toBe(
      'M60 100L78 100Q84 100 84 94L84 46Q84 40 90 40L94 40',
    )
  })

  it('runs straight to a row at the same height, by the same commands', () => {
    const straight = acrossTo(from, { start: 100, end: 140, y: 100 })
    expect(straight).not.toMatch(/NaN/)
    expect(straight.match(/\d+(?= ?[LQ]|$)/g)?.at(-1)).toBe('100')
    const bent = acrossTo(from, { start: 100, end: 140, y: 40 })
    expect(commands(straight)).toBe(commands(bent))
  })

  it('never turns back before a name that is wider than the gap', () => {
    const path = acrossTo({ ...from, end: 90 }, { start: 100, end: 140, y: 40 })
    expect(path.startsWith('M90 100L90 100Q90')).toBe(true)
  })

  it('goes on from the model to levels under it, down the side', () => {
    const model = { start: 100, end: 140, y: 40 }
    const level = { start: 100, end: 130, y: 300 }
    const path = downTo(model, level, 200)
    expect(path).toBe(
      'M140 40L194 40Q200 40 200 46L200 294Q200 300 194 300L130 300',
    )
    expect(commands(path)).toBe(commands(acrossTo(from, model)))
    // No way back for words that reach up to the bend.
    expect(downTo(model, { ...level, end: 198 }, 200)).toMatch(/L194 300$/)
  })

  it('ends at the edge a row was scrolled over', () => {
    expect(withinEdges(5, 10, 90)).toEqual({ y: 10, hidden: 'above' })
    expect(withinEdges(95, 10, 90)).toEqual({ y: 90, hidden: 'below' })
    expect(withinEdges(50, 10, 90)).toEqual({ y: 50, hidden: null })
  })
})
