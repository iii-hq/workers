import { describe, expect, it } from 'vitest'
import { middleTruncationFits } from './spanVisuals'

describe('middleTruncationFits', () => {
  it('keeps the Finder-style cut while the head still reads', () => {
    // "github::webhooks::" + "receive": tail 7 + 4 head chars = 80 px
    expect(middleTruncationFits('github::webhooks::receive', 90)).toBe(true)
  })
  it('falls back to an end ellipsis before the head collapses to a letter', () => {
    // the QA "greceive" / "dpublish" bars
    expect(middleTruncationFits('github::webhooks::receive', 60)).toBe(false)
    expect(middleTruncationFits('durable::publish', 56)).toBe(false)
  })
  it('never cuts a name that fits whole', () => {
    expect(middleTruncationFits('durable::publish', 200)).toBe(true)
  })
})
