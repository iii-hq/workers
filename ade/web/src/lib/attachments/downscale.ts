/**
 * Re-encode a picture that is too large, or in a format no model reads.
 *
 * Everything runs in the browser: the bytes are already here, and a round trip
 * to a worker to shrink a screenshot would be slower than decoding it in
 * place.
 */

import { sniffImageMime } from './image-bytes'

/**
 * Longest edge kept when an image is downscaled: what Claude 4.7 and later read
 * at most. A model that reads less shrinks the picture itself. Above 20
 * pictures in a request Claude refuses one over 3000 px.
 * https://platform.claude.com/docs/en/build-with-claude/vision
 */
export const MAX_IMAGE_EDGE = 2576

/**
 * Longest edge with shrinking switched off (`lib/picture-size`): Claude refuses
 * a larger picture (same page).
 */
export const FULL_SIZE_EDGE = 8000

/**
 * Bytes above which an image is downscaled before sending. The smallest cap of
 * a provider is five megabytes of base64, which inflates by a third, so the
 * ceiling here is on the raw file.
 */
export const MAX_IMAGE_BYTES = 3.5 * 1024 * 1024

export interface Downscaled {
  blob: Blob
  mime: string
}

/** `edge` is the longest edge to keep. */
export type Downscaler = (
  file: File,
  edge?: number,
) => Promise<Downscaled | null>

/**
 * Bytes up to which a shrunk PNG stays a PNG. Every picture in the chat goes
 * out with each request, and some providers cap that at 20 to 30 megabytes.
 */
export const MAX_KEPT_PNG_BYTES = 1.5 * 1024 * 1024

/** JPEG qualities tried in turn until the picture fits. */
const QUALITIES = [0.92, 0.85, 0.7]

/**
 * The dimensions an image is downscaled to: the same aspect ratio, longest
 * edge at the ceiling. An image already inside the ceiling keeps its size:
 * upscaling a small screenshot would add bytes and no detail.
 */
export function fitWithin(
  width: number,
  height: number,
  edge = MAX_IMAGE_EDGE,
): { width: number; height: number } {
  const longest = Math.max(width, height)
  if (longest <= edge) return { width, height }
  const scale = edge / longest
  return {
    width: Math.max(1, Math.round(width * scale)),
    height: Math.max(1, Math.round(height * scale)),
  }
}

/** `quality` is absent for PNG. `null` when the browser cannot encode it. */
export type Encode = (mime: string, quality?: number) => Promise<Blob | null>

/**
 * The first encoding that fits: a PNG stays a PNG, because JPEG smears the
 * small text of a screenshot, unless that is too large. Anything else is JPEG.
 */
export async function encodeToFit(
  encode: Encode,
  keepPng: boolean,
  maxPngBytes = MAX_KEPT_PNG_BYTES,
): Promise<Downscaled | null> {
  if (keepPng) {
    const blob = await encode('image/png')
    if (blob && blob.size <= maxPngBytes) {
      return { blob, mime: 'image/png' }
    }
  }
  for (const quality of QUALITIES) {
    const blob = await encode('image/jpeg', quality)
    if (blob && blob.size <= MAX_IMAGE_BYTES) {
      return { blob, mime: 'image/jpeg' }
    }
  }
  return null
}

async function encodeAt(
  file: File,
  bitmap: ImageBitmap,
  edge: number,
): Promise<Downscaled | null> {
  const { width, height } = fitWithin(bitmap.width, bitmap.height, edge)
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const context = canvas.getContext('2d')
  if (!context) return null
  context.imageSmoothingQuality = 'high'
  context.drawImage(bitmap, 0, 0, width, height)
  const start = new Uint8Array(await file.slice(0, 16).arrayBuffer())
  const encoded = await encodeToFit(
    (mime, quality) => {
      if (mime === 'image/jpeg') {
        // JPEG has no transparency and would show it black.
        context.globalCompositeOperation = 'destination-over'
        context.fillStyle = '#ffffff'
        context.fillRect(0, 0, width, height)
      }
      return new Promise((resolve) => canvas.toBlob(resolve, mime, quality))
    },
    sniffImageMime(start) === 'image/png',
    edge > MAX_IMAGE_EDGE ? MAX_IMAGE_BYTES : MAX_KEPT_PNG_BYTES,
  )
  // A full-size canvas can hold 256 MB: free it before a second one is made.
  canvas.width = 0
  return encoded
}

export const downscaleInBrowser: Downscaler = async (
  file,
  edge = MAX_IMAGE_EDGE,
) => {
  if (typeof createImageBitmap !== 'function') return null
  let bitmap: ImageBitmap
  try {
    bitmap = await createImageBitmap(file)
  } catch {
    return null
  }
  try {
    const full = await encodeAt(file, bitmap, edge)
    // Too many bytes at its own size: smaller is better than not at all.
    if (full || edge <= MAX_IMAGE_EDGE) return full
    return await encodeAt(file, bitmap, MAX_IMAGE_EDGE)
  } finally {
    bitmap.close()
  }
}
