import { describe, expect, it, vi } from 'vitest'

import {
  type Encode,
  encodeToFit,
  fitWithin,
  MAX_IMAGE_BYTES,
  MAX_IMAGE_EDGE,
  MAX_KEPT_PNG_BYTES,
} from './downscale'

describe('fitWithin', () => {
  it('keeps the aspect ratio and caps the longest edge', () => {
    expect(fitWithin(3200, 1600)).toEqual({
      width: MAX_IMAGE_EDGE,
      height: MAX_IMAGE_EDGE / 2,
    })
  })

  /* Upscaling a small screenshot would add bytes and no detail. */
  it('leaves an image inside the ceiling alone', () => {
    expect(fitWithin(800, 600)).toEqual({ width: 800, height: 600 })
  })
})

/** An encoder whose results have the given sizes, by type and quality. */
function encoder(sizes: Record<string, number>) {
  return vi.fn<Encode>(async (mime, quality) => {
    const size = sizes[quality ? `${mime} ${quality}` : mime]
    if (size === undefined) return null
    const blob = new Blob([], { type: mime })
    Object.defineProperty(blob, 'size', { value: size })
    return blob
  })
}

describe('encodeToFit', () => {
  it('keeps a screenshot a PNG when it fits', async () => {
    const encode = encoder({ 'image/png': 1000, 'image/jpeg 0.92': 500 })
    expect((await encodeToFit(encode, true))?.mime).toBe('image/png')
    expect(encode).toHaveBeenCalledTimes(1)
  })

  it('makes a JPEG of a PNG that is still too large', async () => {
    const encode = encoder({
      'image/png': MAX_KEPT_PNG_BYTES + 1,
      'image/jpeg 0.92': MAX_IMAGE_BYTES + 1,
      'image/jpeg 0.85': MAX_IMAGE_BYTES,
    })
    expect((await encodeToFit(encode, true))?.mime).toBe('image/jpeg')
    expect(encode).toHaveBeenLastCalledWith('image/jpeg', 0.85)
  })

  it('makes a JPEG of any other format', async () => {
    const encode = encoder({ 'image/png': 1, 'image/jpeg 0.92': 1 })
    expect((await encodeToFit(encode, false))?.mime).toBe('image/jpeg')
  })

  it('keeps a larger PNG when it may', async () => {
    const encode = encoder({ 'image/png': MAX_IMAGE_BYTES })
    const kept = await encodeToFit(encode, true, MAX_IMAGE_BYTES)
    expect(kept?.mime).toBe('image/png')
  })

  it('gives up when nothing fits', async () => {
    expect(await encodeToFit(encoder({}), true)).toBeNull()
  })
})
