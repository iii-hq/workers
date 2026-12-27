/**
 * What a picture is, read from its own first bytes.
 *
 * A file's name and the type the browser gives it are guesses: a WebP saved as
 * `shot.png` is `image/png` to both. A provider reads the bytes, refuses the
 * mismatch, and the picture goes out again with every later message.
 */

const ascii = (bytes: Uint8Array, at: number, length: number): string =>
  String.fromCharCode(...bytes.subarray(at, at + length))

/** The brands of the ISO container (`ftyp`) that hold a still picture. */
const FTYP_MIME: Record<string, string> = {
  avif: 'image/avif',
  avis: 'image/avif',
  heic: 'image/heic',
  heix: 'image/heic',
  heim: 'image/heic',
  heis: 'image/heic',
  hevc: 'image/heic',
  hevx: 'image/heic',
  mif1: 'image/heif',
  msf1: 'image/heif',
}

/** The picture type these bytes begin, or `null` when they begin none. */
export function sniffImageMime(bytes: Uint8Array): string | null {
  if (ascii(bytes, 0, 8) === '\x89PNG\r\n\x1a\n') return 'image/png'
  if (ascii(bytes, 0, 3) === '\xff\xd8\xff') return 'image/jpeg'
  if (/^GIF8[79]a$/.test(ascii(bytes, 0, 6))) return 'image/gif'
  if (ascii(bytes, 0, 4) === 'RIFF' && ascii(bytes, 8, 4) === 'WEBP') {
    return 'image/webp'
  }
  if (ascii(bytes, 4, 4) === 'ftyp') {
    return FTYP_MIME[ascii(bytes, 8, 4)] ?? null
  }
  if (/^(II\*\0|MM\0\*)$/.test(ascii(bytes, 0, 4))) return 'image/tiff'
  if (ascii(bytes, 0, 2) === 'BM') return 'image/bmp'
  return null
}

/** Whether this browser can open the picture. Injectable for tests. */
export type PictureCheck = (picture: Blob) => Promise<boolean>

/** `true` too where there is no decoder to ask. */
export const opensInBrowser: PictureCheck = async (picture) => {
  if (typeof createImageBitmap !== 'function') return true
  try {
    const bitmap = await createImageBitmap(picture)
    bitmap.close()
    return true
  } catch {
    return false
  }
}
