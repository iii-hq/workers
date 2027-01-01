import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { Attachment } from '@/types/chat'
import { FULL_SIZE_EDGE, MAX_IMAGE_BYTES, MAX_IMAGE_EDGE } from './downscale'
import {
  dimensionsOf,
  exceedsEdge,
  expandImageAttachments,
  imageMimeOf,
  isImageAttachment,
  MAX_IMAGES_PER_SEND,
  MAX_SOURCE_IMAGE_BYTES,
  needsDownscale,
} from './images'
import { failureBlock } from './shared'

const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]
const text = (value: string) => [...value].map((char) => char.charCodeAt(0))
const WEBP = [...text('RIFF'), 0, 0, 0, 0, ...text('WEBP')]
const HEIC = [0, 0, 0, 24, ...text('ftypheic')]

function image(
  name = 'shot.png',
  type = 'image/png',
  size = 1024,
  start = type === 'image/heic' ? HEIC : PNG,
): Attachment {
  const bytes = new Uint8Array(Math.max(size, start.length))
  bytes.set(start)
  const file = new File([bytes], name, { type })
  return { id: name, name, size, type, file }
}

/** A file that reports a size without allocating it. */
function oversized(name: string, type: string, size: number): Attachment {
  const attachment = image(name, type, 8)
  Object.defineProperty(attachment.file as File, 'size', { value: size })
  return { ...attachment, size }
}

describe('isImageAttachment', () => {
  it('takes the declared type first and the extension second', () => {
    expect(isImageAttachment(image())).toBe(true)
    expect(isImageAttachment(image('photo.HEIC', ''))).toBe(true)
    expect(isImageAttachment(image('notes.txt', 'text/plain'))).toBe(false)
  })
})

describe('imageMimeOf', () => {
  it('normalises jpg to the type providers expect', () => {
    expect(imageMimeOf(image('a.jpg', ''))).toBe('image/jpeg')
    expect(imageMimeOf(image('a.png', 'image/png'))).toBe('image/png')
  })
})

/** A PNG header carrying the given dimensions and nothing else of substance. */
function pngHeader(width: number, height: number): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(new ArrayBuffer(32))
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
  const be = (at: number, value: number) => {
    bytes[at] = (value >>> 24) & 0xff
    bytes[at + 1] = (value >>> 16) & 0xff
    bytes[at + 2] = (value >>> 8) & 0xff
    bytes[at + 3] = value & 0xff
  }
  be(16, width)
  be(20, height)
  return bytes
}

describe('dimensionsOf', () => {
  it('reads a PNG header without decoding the image', () => {
    expect(dimensionsOf(pngHeader(8000, 1200))).toEqual({
      width: 8000,
      height: 1200,
    })
  })

  it('reads a JPEG start-of-frame past its other segments', () => {
    // SOI, an APP0 segment to skip, then SOF0 carrying 4000x3000.
    const bytes = new Uint8Array([
      0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00, 0xff, 0xc0, 0x00, 0x11,
      0x08, 0x0b, 0xb8, 0x0f, 0xa0, 0x03, 0x01, 0x22, 0x00,
    ])
    expect(dimensionsOf(bytes)).toEqual({ width: 4000, height: 3000 })
  })

  it('says nothing for a format it does not parse', () => {
    expect(dimensionsOf(new Uint8Array([0x00, 0x01, 0x02, 0x03]))).toBeNull()
  })
})

describe('dimensionsOf a WebP', () => {
  const webp = (kind: string, at: number, size: number[]) => {
    const bytes = new Uint8Array(40)
    bytes.set([...WEBP, ...text(kind)])
    bytes.set(size, at)
    return bytes
  }
  it('reads all three kinds', () => {
    const lossy = webp('VP8 ', 26, [0x10, 0x27, 0xd0, 0x07])
    expect(dimensionsOf(lossy)).toEqual({ width: 10_000, height: 2000 })
    const extended = webp('VP8X', 24, [0x0f, 0x27, 0, 0xcf, 0x07, 0])
    expect(dimensionsOf(extended)).toEqual({ width: 10_000, height: 2000 })
    // 14 bits each, less one: 9999 and 1999.
    const packed = 9999 | (1999 << 14)
    const lossless = webp(
      'VP8L',
      21,
      [0, 8, 16, 24].map((by) => (packed >>> by) & 255),
    )
    expect(dimensionsOf(lossless)).toEqual({ width: 10_000, height: 2000 })
  })
})

describe('exceedsEdge', () => {
  /* Bytes are a poor proxy for pixels: a flat-coloured screenshot compresses to
     almost nothing at eight thousand pixels wide, and every one of those pixels
     is billed. */
  it('catches a tiny file with enormous dimensions', () => {
    expect(exceedsEdge(pngHeader(8000, 1200))).toBe(true)
    expect(exceedsEdge(pngHeader(1200, 800))).toBe(false)
  })
})

describe('needsDownscale', () => {
  it('triggers on the byte ceiling', () => {
    expect(needsDownscale({ size: MAX_IMAGE_BYTES + 1 })).toBe(true)
    expect(needsDownscale({ size: 1024 })).toBe(false)
  })
})

describe('expandImageAttachments', () => {
  const neverDownscales = vi.fn().mockResolvedValue(null)

  /* The inline copy names its stored original so a transcript read can
     leave the bytes out and the chip fetch them on view. A chip the store
     never took has no id, and its block must not invent one. */
  it('stamps the stored id on the image block when the chip has one', async () => {
    const result = await expandImageAttachments(
      [{ ...image(), attachmentId: 'a_1' }, image('other.png')],
      neverDownscales,
    )
    expect(result.images).toHaveLength(2)
    expect(result.images[0].attachment_id).toBe('a_1')
    expect(result.images[1]).not.toHaveProperty('attachment_id')
  })

  it('sends a supported image as a native image block', async () => {
    const result = await expandImageAttachments([image()], neverDownscales)

    expect(result.images).toHaveLength(1)
    expect(result.images[0].type).toBe('image')
    expect(result.images[0].mime).toBe('image/png')
    expect(result.images[0].data.length).toBeGreaterThan(0)
    expect(result.blocks).toEqual([])
    expect(result.failures).toEqual([])
  })

  /* A WebP saved as `shot.png` is refused by a provider under the name's type,
     with every later message too. */
  it('sends a wrongly named picture under the type its bytes say', async () => {
    const result = await expandImageAttachments(
      [image('shot.png', 'image/png', 64, WEBP)],
      neverDownscales,
    )
    expect(result.images[0].mime).toBe('image/webp')
    expect(result.failures).toEqual([])
  })

  it('converts a photo whose name and type do not say it is HEIC', async () => {
    const downscale = vi.fn().mockResolvedValue({
      blob: new Blob([new Uint8Array(64)]),
      mime: 'image/jpeg',
    })
    const result = await expandImageAttachments(
      [image('IMG_1.jpg', 'image/jpeg', 64, HEIC)],
      downscale,
    )
    expect(result.images[0].mime).toBe('image/jpeg')
    expect(downscale).toHaveBeenCalledTimes(1)
  })

  it('leaves out a file that is no picture, and says so', async () => {
    const result = await expandImageAttachments(
      [image('page.png', 'image/png', 64, text('<html>')), image('good.png')],
      neverDownscales,
    )
    expect(result.images).toHaveLength(1)
    expect(result.blocks[0]).toContain('damaged or is not a picture')
    expect(result.failures).toEqual([
      { name: 'page.png', reason: 'the file is damaged or is not a picture' },
    ])
  })

  it('says so when the file is gone from the disk, and sends the others', async () => {
    const gone = image('gone.png')
    vi.spyOn(gone.file as File, 'arrayBuffer').mockRejectedValue(
      new DOMException('gone', 'NotFoundError'),
    )
    const result = await expandImageAttachments(
      [gone, image('good.png')],
      neverDownscales,
    )
    expect(result.images).toHaveLength(1)
    expect(result.failures[0].reason).toContain('could not be read')
  })

  it('leaves out a picture that does not open', async () => {
    const result = await expandImageAttachments(
      [image('cut.png'), image('big.png', 'image/png', MAX_IMAGE_BYTES + 1)],
      neverDownscales,
      async () => false,
    )
    expect(result.images).toEqual([])
    expect(result.failures.map((failure) => failure.reason)).toEqual([
      'the file is damaged or is not a picture',
      'the file is damaged or is not a picture',
    ])
  })

  /* A `.heic` from a phone is a file no provider decodes. A block saying so
     beats an API error the person never sees. */
  it('refuses a format no model reads when it cannot be converted', async () => {
    const result = await expandImageAttachments(
      [image('photo.heic', 'image/heic')],
      neverDownscales,
    )

    expect(result.images).toEqual([])
    expect(result.blocks[0]).toContain('not a format a model can read')
    expect(result.failures).toHaveLength(1)
  })

  it('converts an unsupported format when the browser can', async () => {
    const downscale = vi.fn().mockResolvedValue({
      blob: new Blob([new Uint8Array(64)]),
      mime: 'image/jpeg',
    })
    const result = await expandImageAttachments(
      [image('photo.heic', 'image/heic')],
      downscale,
    )

    expect(downscale).toHaveBeenCalled()
    expect(result.images[0].mime).toBe('image/jpeg')
    expect(result.read[0].label).toContain('resized')
  })

  /* The regression this closes: a highly compressed image sailed under the
     byte ceiling and was sent at full resolution. */
  it('downscales a small file whose pixels are over the edge ceiling', async () => {
    const downscale = vi.fn().mockResolvedValue({
      blob: new Blob([new Uint8Array(32)]),
      mime: 'image/jpeg',
    })
    const header = pngHeader(8000, 1200)
    const attachment: Attachment = {
      id: 'wide.png',
      name: 'wide.png',
      size: header.length,
      type: 'image/png',
      file: new File([header], 'wide.png', { type: 'image/png' }),
    }
    const result = await expandImageAttachments([attachment], downscale)

    expect(downscale).toHaveBeenCalledTimes(1)
    expect(result.images).toHaveLength(1)
    expect(result.read[0].label).toContain('resized')
  })

  it('leaves a picture its size when shrinking is off, up to what a model takes', async () => {
    const downscale = vi.fn().mockResolvedValue(null)
    const send = (width: number) => {
      const file = new File([pngHeader(width, 1200)], 'wide.png')
      const attachment = { id: 'w', name: 'wide.png', type: 'image/png', file }
      return expandImageAttachments(
        [{ ...attachment, size: file.size }],
        downscale,
        async () => true,
        FULL_SIZE_EDGE,
      )
    }
    expect((await send(FULL_SIZE_EDGE)).read[0].label).not.toContain('resized')
    expect(downscale).not.toHaveBeenCalled()
    await send(FULL_SIZE_EDGE + 1)
    expect(downscale).toHaveBeenCalledWith(expect.any(File), FULL_SIZE_EDGE)
  })

  describe('with shrinking switched off', () => {
    beforeEach(() => {
      vi.stubGlobal('localStorage', { getItem: () => 'false' })
    })
    afterEach(() => {
      vi.unstubAllGlobals()
    })
    const wide = (size = 0) => {
      const header = pngHeader(5000, 1200)
      const bytes = new Uint8Array(Math.max(size, header.length))
      bytes.set(header)
      const file = new File([bytes], 'wide.png', { type: 'image/png' })
      const { name, type } = file
      return { id: 'w', name, type, size: file.size, file }
    }

    it('follows the setting', async () => {
      const downscale = vi.fn().mockResolvedValue(null)
      const opens = async () => true
      const { read } = await expandImageAttachments([wide()], downscale, opens)
      expect(read[0].label).not.toContain('resized')
      expect(downscale).not.toHaveBeenCalled()
    })

    // Prevents: a message whose pictures alone are too large for a provider.
    it('shrinks the ones past what a message may hold', async () => {
      const downscale = vi.fn().mockResolvedValue({
        blob: new Blob(['small']),
        mime: 'image/jpeg',
      })
      const pictures = Array.from({ length: 5 }, () => wide(3 * 1024 * 1024))
      const { images } = await expandImageAttachments(
        pictures,
        downscale,
        async () => true,
      )
      expect(images).toHaveLength(5)
      expect(downscale).toHaveBeenCalledExactlyOnceWith(
        expect.any(File),
        MAX_IMAGE_EDGE,
      )
    })
  })

  it('downscales an image over the byte ceiling', async () => {
    const downscale = vi.fn().mockResolvedValue({
      blob: new Blob([new Uint8Array(32)]),
      mime: 'image/jpeg',
    })
    const big = oversized('screenshot.png', 'image/png', MAX_IMAGE_BYTES + 1)
    const result = await expandImageAttachments([big], downscale)

    expect(downscale).toHaveBeenCalledTimes(1)
    expect(result.images).toHaveLength(1)
    expect(result.read[0].label).toContain('resized')
  })

  it('reports an oversized image the browser could not resize', async () => {
    const big = oversized('screenshot.png', 'image/png', MAX_IMAGE_BYTES + 1)
    const result = await expandImageAttachments([big], neverDownscales)

    expect(result.images).toEqual([])
    expect(result.blocks[0]).toContain('could not be resized')
    expect(result.failures).toHaveLength(1)
  })

  /* Past this size the browser stalls the tab decoding it, so nothing is even
     attempted. */
  it('refuses an enormous source file outright', async () => {
    const downscale = vi.fn()
    const enormous = oversized(
      'raw.png',
      'image/png',
      MAX_SOURCE_IMAGE_BYTES + 1,
    )
    const result = await expandImageAttachments([enormous], downscale)

    expect(downscale).not.toHaveBeenCalled()
    expect(result.blocks[0]).toContain('too large to send')
  })

  it('reports the images past the per-send ceiling instead of dropping them', async () => {
    const many = Array.from({ length: MAX_IMAGES_PER_SEND + 1 }, (_, i) =>
      image(`shot-${i}.png`),
    )
    const result = await expandImageAttachments(many, neverDownscales)

    expect(result.images).toHaveLength(MAX_IMAGES_PER_SEND)
    expect(result.failures).toHaveLength(1)
    expect(result.failures[0].reason).toContain('per message')
  })

  it('puts the stored id on the stub of every image it did not send', async () => {
    const many = Array.from({ length: MAX_IMAGES_PER_SEND + 1 }, (_, i) => ({
      ...image(`photo-${i}.heic`, 'image/heic'),
      attachmentId: `a_${i}`,
    }))
    many[0].size = MAX_SOURCE_IMAGE_BYTES + 1
    const { blocks, failures } = await expandImageAttachments(
      many,
      neverDownscales,
    )

    expect(blocks).toEqual(
      many.map((a, i) => failureBlock(a.name, failures[i].reason, `a_${i}`)),
    )
  })
})
