import { describe, expect, it } from 'vitest'
import { formatSpanCount } from './spanCount'

describe('formatSpanCount', () => {
  it('says one span, not "1 spans"', () => {
    expect(formatSpanCount(1)).toBe('1 span')
  })
  it('pluralises and groups thousands', () => {
    expect(formatSpanCount(15)).toBe('15 spans')
    expect(formatSpanCount(1200)).toBe('1,200 spans')
  })
  it('counts the shown spans against the total', () => {
    expect(formatSpanCount(15, 3)).toBe('3 of 15 spans')
    expect(formatSpanCount(1, 0)).toBe('0 of 1 span')
  })
})
