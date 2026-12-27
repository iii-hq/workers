import { describe, expect, it } from 'vitest'
import { releaseEndsPushToTalk } from './press'

describe('mic press', () => {
  it('treats a slow tap as a tap, so dictation keeps listening', () => {
    expect(releaseEndsPushToTalk(50)).toBe(false)
    expect(releaseEndsPushToTalk(599)).toBe(false)
  })

  it('ends push-to-talk when the mic was really held', () => {
    expect(releaseEndsPushToTalk(600)).toBe(true)
    expect(releaseEndsPushToTalk(3000)).toBe(true)
  })
})
