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

  it('waits as long as output keeps coming', () => {
    const gap = createOutputGap(lost)
    for (let n = 0; n < 6; n += 1) {
      gap.arrived(true)
      vi.advanceTimersByTime(1_500)
    }
    expect(lost).not.toHaveBeenCalled()
    gap.arrived(false)
    vi.advanceTimersByTime(60_000)
    expect(lost).not.toHaveBeenCalled()
  })

  it('gives a piece up once nothing comes any more', () => {
    const gap = createOutputGap(lost)
    gap.arrived(true)
    vi.advanceTimersByTime(1_999)
    expect(lost).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(lost).toHaveBeenCalledTimes(1)
  })

  it('gives a piece up after ten seconds, whatever else comes', () => {
    const gap = createOutputGap(lost)
    for (let n = 0; n < 20; n += 1) {
      gap.arrived(true)
      vi.advanceTimersByTime(500)
    }
    expect(lost).toHaveBeenCalledTimes(1)
  })

  it('counts each gap for itself', () => {
    const gap = createOutputGap(lost)
    for (let n = 0; n < 20; n += 1) {
      gap.arrived(true)
      vi.advanceTimersByTime(900)
      gap.arrived(false)
    }
    vi.advanceTimersByTime(60_000)
    expect(lost).not.toHaveBeenCalled()
  })

  it('forgets a gap when the terminal goes', () => {
    const gap = createOutputGap(lost)
    gap.arrived(true)
    gap.clear()
    vi.advanceTimersByTime(60_000)
    expect(lost).not.toHaveBeenCalled()
  })
})
