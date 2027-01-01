/**
 * A picked file as a project's picture: drawn at no more than 128 by 128
 * pixels and written again, so what is stored is small and is pixels only.
 * An SVG goes through the same drawing, never as markup.
 */
import { fitWithin } from '@/lib/attachments/images'

export const PICTURE_EDGE = 128
/** The harness's limit on the data URL, in characters. */
export const PICTURE_MAX = 48 * 1024
const FILE_MAX_MB = 10
const SVG = 'image/svg+xml'
const TYPES = ['image/png', 'image/jpeg', 'image/webp', SVG]
export const PICTURE_ACCEPT = TYPES.join(',')

const UNREADABLE = "This picture can't be read. Try another one."

/** Tried in this order: a PNG keeps every pixel, a JPEG is always small. */
const FORMATS = [
  ['image/png', undefined],
  ['image/webp', 0.9],
  ['image/jpeg', 0.85],
  ['image/jpeg', 0.6],
] as const

/** Writes the drawn picture in one format, as a data URL. */
export type PictureEncoder = (type: string, quality?: number) => string

/** The first format small enough; null when none is. */
export function encodeWithin(
  encode: PictureEncoder,
  max = PICTURE_MAX,
): string | null {
  for (const [type, quality] of FORMATS) {
    const data = encode(type, quality)
    // A browser that can't write a format answers a PNG instead.
    if (data.startsWith(`data:${type};base64,`) && data.length <= max)
      return data
  }
  return null
}

/** The size to draw at. An SVG has no pixels of its own, so it fills it. */
export function pictureSize(
  width: number,
  height: number,
  svg: boolean,
): { width: number; height: number } {
  // Some browsers give an SVG without a size 0 by 0.
  if (!(width > 0 && height > 0))
    return { width: PICTURE_EDGE, height: PICTURE_EDGE }
  if (!svg) return fitWithin(width, height, PICTURE_EDGE)
  const scale = PICTURE_EDGE / Math.max(width, height)
  return {
    width: Math.max(1, Math.round(width * scale)),
    height: Math.max(1, Math.round(height * scale)),
  }
}

/** The units with a length of their own, in pixels. */
const UNITS: Readonly<Record<string, number>> = {
  '': 1,
  px: 1,
  in: 96,
  cm: 96 / 2.54,
  mm: 96 / 25.4,
  q: 96 / 101.6,
  pt: 96 / 72,
  pc: 16,
}

/**
 * An SVG with a size: many logos have only a `viewBox`, and what a browser
 * draws for one without a size differs, down to nothing at all. Parsed, never
 * put on the page.
 */
export function sizedSvg(markup: string): string {
  const svg = new DOMParser().parseFromString(markup, SVG).documentElement
  if (svg.localName !== 'svg') throw new Error('no SVG')
  const box = (svg.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/)
  const of = (name: string) => {
    const value = (svg.getAttribute(name) ?? '').trim()
    const unit = /^[\d.]+([a-z]*)$/i.exec(value)?.[1].toLowerCase()
    // Any other (100%, 1em) says nothing about the drawing's shape.
    const pixels = unit === undefined ? 0 : (UNITS[unit] ?? 0)
    return pixels && Number.parseFloat(value) * pixels
  }
  const [width, height] = [of('width'), of('height')]
  // Both from one place: the two are measured in different units.
  const size =
    width && height
      ? pictureSize(width, height, true)
      : pictureSize(Number(box[2]), Number(box[3]), true)
  svg.setAttribute('width', String(size.width))
  svg.setAttribute('height', String(size.height))
  if (!svg.hasAttribute('viewBox') && width && height)
    svg.setAttribute('viewBox', `0 0 ${width} ${height}`)
  return new XMLSerializer().serializeToString(svg)
}

/** Draws a file; rejects when the browser can't read it. */
export type PictureDrawer = (file: File) => Promise<PictureEncoder>

const drawInBrowser: PictureDrawer = async (file) => {
  const drawable =
    file.type === SVG
      ? new Blob([sizedSvg(await file.text())], { type: SVG })
      : file
  const url = URL.createObjectURL(drawable)
  try {
    // An `<img>` runs no script of an SVG and loads nothing it links to.
    const image = new Image()
    image.src = url
    await image.decode()
    const { width, height } = pictureSize(
      image.naturalWidth,
      image.naturalHeight,
      file.type === SVG,
    )
    const canvas = document.createElement('canvas')
    canvas.width = width
    canvas.height = height
    const context = canvas.getContext('2d')
    if (!context) throw new Error('no canvas')
    context.drawImage(image, 0, 0, width, height)
    return (type, quality) => {
      if (type === 'image/jpeg') {
        // A JPEG has no see-through parts and would paint them black.
        context.globalCompositeOperation = 'destination-over'
        context.fillStyle = 'white'
        context.fillRect(0, 0, width, height)
      }
      return canvas.toDataURL(type, quality)
    }
  } finally {
    URL.revokeObjectURL(url)
  }
}

/** The file as a data URL the harness takes, or an error to show as it is. */
export async function projectPictureFrom(
  file: File,
  draw: PictureDrawer = drawInBrowser,
): Promise<string> {
  if (!TYPES.includes(file.type))
    throw new Error('Choose a PNG, JPEG, WebP or SVG.')
  if (file.size > FILE_MAX_MB * 1024 * 1024)
    throw new Error(`The file is too large: at most ${FILE_MAX_MB} MB.`)
  let data: string | null
  try {
    data = encodeWithin(await draw(file))
  } catch {
    throw new Error(UNREADABLE)
  }
  if (!data) throw new Error('This picture stays too large. Try another one.')
  return data
}
