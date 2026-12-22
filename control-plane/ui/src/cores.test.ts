import { describe, expect, it } from 'vitest'
import { coreFills, coresOf, coresText, coresWord, machineCores, rulerWidth } from './cores'

describe('CPU in cores', () => {
  it('turns both readings into cores', () => {
    expect(coresOf(140)).toBeCloseTo(1.4)
    expect(machineCores(41, 8)).toBeCloseTo(3.28)
    expect(coresOf(null)).toBeNull()
    expect(machineCores(41, null)).toBeNull()
  })
  it('says a whole core as a word, anything else as a number', () => {
    expect([1.4, 1, 3, 0.4].map(coresText)).toEqual(['1.4 cores', '1 core', '3 cores', '0.4 cores'])
    expect([0.02, 0.4, 0.98, 1, 1.04, 1.4, 3, 0].map(coresWord)).toEqual(['0.0', '0.4', '1 core', '1 core', '1 core', '1.4', '3 cores', '0.0'])
  })
  it('one full column is one core, from the left when only the total is known', () => {
    expect(coreFills(1.5, 4)).toEqual([1, 0.5, 0, 0])
    expect(coreFills(null, 2)).toEqual([0, 0])
  })
  it("draws each core's own load when the machine says it", () => {
    expect(coreFills(1, 2, [30, 70])).toEqual([0.3, 0.7])
  })
  it('keeps a big machine inside its cell', () => {
    expect(coreFills(64, 128)).toHaveLength(32)
    expect(coreFills(64, 128).filter((f) => f === 1)).toHaveLength(16)
    expect(rulerWidth(8)).toBe(46)
    expect(rulerWidth(128)).toBe(95)
  })
})
