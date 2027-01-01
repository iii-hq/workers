import { describe, expect, it } from 'vitest'

import { sniffImageMime } from './image-bytes'

const bytes = (value: string) =>
  Uint8Array.from(value, (char) => char.charCodeAt(0))

describe('sniffImageMime', () => {
  it.each([
    ['image/png', '\x89PNG\r\n\x1a\n\0\0'],
    ['image/jpeg', '\xff\xd8\xff\xe0'],
    ['image/gif', 'GIF89a'],
    ['image/webp', 'RIFF\x10\0\0\0WEBPVP8 '],
    ['image/heic', '\0\0\0\x18ftypheic'],
    ['image/heif', '\0\0\0\x18ftypmif1'],
    ['image/avif', '\0\0\0\x18ftypavif'],
    ['image/tiff', 'II*\0'],
    ['image/bmp', 'BM\x10\0'],
  ])('reads %s', (mime, start) => {
    expect(sniffImageMime(bytes(start))).toBe(mime)
  })

  it.each([
    ['nothing', ''],
    ['a page saved as a picture', '<!doctype html>'],
    ['a WAV, which is RIFF too', 'RIFF\x10\0\0\0WAVEfmt '],
    ['a video, which is ftyp too', '\0\0\0\x18ftypisom'],
    ['a PNG cut inside its signature', '\x89PNG'],
  ])('says null for %s', (_, start) => {
    expect(sniffImageMime(bytes(start))).toBeNull()
  })
})
