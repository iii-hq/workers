import { describe, expect, it } from 'vitest'
import { sizeOf } from '../src/size'

describe('how large a file is', () => {
  it('is said in the largest part of which there is one, without a needless .0', () => {
    expect([0, 812, 655_360, 3_250_586, 25 * 1024 * 1024, 1.5 * 1024 ** 3].map(sizeOf)).toEqual([
      '0 B',
      '812 B',
      '640 KB',
      '3.1 MB',
      '25 MB',
      '1.5 GB',
    ])
  })
  it('never says 1024 of a part', () => {
    expect(sizeOf(1024 * 1024 - 1)).toBe('1 MB')
  })
})
