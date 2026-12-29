import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createOutputGap } from '../output-gap'

describe('createOutputGap', () => {
  const lost = vi.fn()
  beforeEach(() => {
    vi.useFakeTimers()
    lost.mockReset()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('waits while other output keeps coming, and forgets a gap that closed', () => {
    const gap = createOutputGap(lost)
    for (let n = 0; n < 3; n += 1) {
      gap.arrived(5)
      vi.advanceTimersByTime(3_000)
    }
    expect(lost).not.toHaveBeenCalled()
    gap.arrived(null)
    vi.advanceTimersByTime(60_000)
    expect(lost).not.toHaveBeenCalled()
  })

  it('gives a piece up once nothing comes any more', () => {
    const gap = createOutputGap(lost)
    gap.arrived(5)
    vi.advanceTimersByTime(4_999)
    expect(lost).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(lost).toHaveBeenCalledTimes(1)
  })

  it('gives a piece up after ten seconds, whatever else comes', () => {
    const gap = createOutputGap(lost)
    for (let n = 0; n < 20; n += 1) {
      gap.arrived(5)
      vi.advanceTimersByTime(500)
    }
    expect(lost).toHaveBeenCalledTimes(1)
  })

  it('counts each piece for itself, also when the next is missing already', () => {
    const gap = createOutputGap(lost)
    for (let piece = 0; piece < 40; piece += 1) {
      gap.arrived(piece)
      vi.advanceTimersByTime(900)
    }
    expect(lost).not.toHaveBeenCalled()
  })

  it('forgets a gap when the terminal goes', () => {
    const gap = createOutputGap(lost)
    gap.arrived(5)
    gap.clear()
    vi.advanceTimersByTime(60_000)
    expect(lost).not.toHaveBeenCalled()
  })
})
