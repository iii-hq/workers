/** The marked picture as a file: the original at its full size, painted on. */

import { type Drawing, marksOf, readDrawing } from './drawing'
import { needsNumber, numbered } from './marks'
import { paintMarks, themeColors } from './paint-marks'

const CLOSED = 'This picture can’t be opened'

/** The picture as the browser shows it, turned the way its EXIF data says. */
export async function loadImage(url: string): Promise<HTMLImageElement> {
  const image = new Image()
  await new Promise((resolve, reject) => {
    image.onload = resolve
    image.onerror = () => reject(new Error(CLOSED))
    image.src = url
  })
  if (image.naturalWidth === 0 || image.naturalHeight === 0) throw new Error('This picture has no size')
  return image
}

/** A picture from a file, all of it. An `<img>` shows as much of a file that
 * was cut off as there is, and says nothing; a bitmap is refused. An SVG is
 * text and never half there, and Chromium makes no bitmap of one. */
export async function openFile(picture: Blob, url: string): Promise<HTMLImageElement> {
  const isSvg = picture.type.startsWith('image/svg+xml')
  const whole = isSvg
    ? null
    : createImageBitmap(picture).then(
        (bitmap) => bitmap.close(),
        () => {
          throw new Error(CLOSED)
        },
      )
  const [image] = await Promise.all([loadImage(url), whole])
  return image
}

/** What the file really is: its name and type may say something else. */
async function kindOf(picture: Blob): Promise<'jpeg' | 'photo' | 'other'> {
  const bytes = new Uint8Array(await picture.slice(0, 12).arrayBuffer())
  const letters = String.fromCharCode(...bytes)
  if (letters.startsWith('\xff\xd8\xff')) return 'jpeg'
  // WebP and AVIF hold photos as well as graphics with see-through parts.
  return /^RIFF.{4}WEBP$/s.test(letters) || /^.{4}ftypavi[fs]$/s.test(letters) ? 'photo' : 'other'
}

const STRIP = 256

function seesThrough(context: CanvasRenderingContext2D): boolean {
  const { width, height } = context.canvas
  // In strips: all pixels of a large photo at once are a hundred megabytes.
  for (let top = 0; top < height; top += STRIP) {
    const { data } = context.getImageData(0, top, width, Math.min(STRIP, height - top))
    for (let i = 3; i < data.length; i += 4) if (data[i] !== 255) return true
  }
  return false
}

/** Past a browser's largest canvas nothing is painted, and nothing is said. */
function holdsPixels(context: CanvasRenderingContext2D): boolean {
  const [x, y] = [context.canvas.width - 1, context.canvas.height - 1]
  context.fillRect(x, y, 1, 1)
  const painted = context.getImageData(x, y, 1, 1).data[3] === 255
  context.clearRect(x, y, 1, 1)
  return painted
}

export interface PaintOptions {
  /** What `DrawOnPicture` had: with `false`, only pins and marks with a note
   * have their number in the picture, as on the screen. */
  notes?: boolean
}

/**
 * `picture`, the original, with the drawing on it, as large as it is. A JPEG
 * stays one, and so does a WebP or an AVIF nothing shines through; everything
 * else becomes a PNG.
 *
 * Rejects when the browser can't open or hold all of the picture, and when the
 * drawing is broken or of a picture of another size. There is never an empty
 * or a half painted result.
 */
export async function paint(picture: Blob, drawing: Drawing, { notes = true }: PaintOptions = {}): Promise<Blob> {
  const read = readDrawing(drawing)
  if (!read) throw new Error('These marks can’t be read')
  const url = URL.createObjectURL(picture)
  const canvas = document.createElement('canvas')
  try {
    const image = await openFile(picture, url)
    const size = { width: image.naturalWidth, height: image.naturalHeight }
    if (size.width !== read.width || size.height !== read.height) {
      throw new Error('These marks belong to a picture of another size')
    }
    Object.assign(canvas, size)
    const context = canvas.getContext('2d')
    if (!context || !holdsPixels(context)) throw new Error('This picture is too large to paint on in this browser')
    context.drawImage(image, 0, 0)
    const kind = await kindOf(picture)
    const type = kind === 'jpeg' || (kind === 'photo' && !seesThrough(context)) ? 'image/jpeg' : 'image/png'
    const marks = numbered(marksOf(read), notes ? undefined : needsNumber)
    paintMarks(context, marks, size, { left: 0, top: 0, ...size }, themeColors())
    const painted = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.92))
    if (!painted?.size) throw new Error('The marked picture couldn’t be written')
    return painted
  } finally {
    URL.revokeObjectURL(url)
    // Phones count a canvas against the page until it is empty.
    canvas.width = 0
    canvas.height = 0
  }
}
