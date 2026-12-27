/*
 * Many logos are one dark colour on nothing, which can't be seen in the dark
 * theme, or a white one, which can't be seen in the light one.
 */

export type PictureGround = 'light' | 'dark'

/** Enough to tell the colours of an icon, and quick for a whole list. */
const EDGE = 24
/** Of 255. An edge is half see-through and says nothing. */
const SEEN = 128
const DARK = 70
const LIGHT = 215
/** So much of it, so that a detail in another colour doesn't count. */
const MOST = 0.95

/**
 * The ground a picture needs where the page has none like it, from its pixels
 * (`ImageData.data`). Null for one that has its own ground, or more colours.
 */
export function groundFor(pixels: ArrayLike<number>): PictureGround | null {
  let [clear, seen, dark, light] = [0, 0, 0, 0]
  for (let at = 0; at < pixels.length; at += 4) {
    if (pixels[at + 3] === 0) clear += 1
    if (pixels[at + 3] < SEEN) continue
    seen += 1
    const brightness =
      0.2126 * pixels[at] + 0.7152 * pixels[at + 1] + 0.0722 * pixels[at + 2]
    if (brightness < DARK) dark += 1
    if (brightness > LIGHT) light += 1
  }
  // Rounded corners alone are no see-through picture.
  if (seen === 0 || clear * 5 < pixels.length / 4) return null
  if (dark >= seen * MOST) return 'light'
  if (light >= seen * MOST) return 'dark'
  return null
}

/** The ground of a picture that has loaded. One that knows the theme by itself
 * needs none, and neither does one the browser doesn't let anybody read. */
export function groundOf(image: HTMLImageElement): PictureGround | null {
  if (knowsTheTheme(image.src)) return null
  try {
    const canvas = document.createElement('canvas')
    canvas.width = EDGE
    canvas.height = EDGE
    const context = canvas.getContext('2d', { willReadFrequently: true })
    if (!context) return null
    context.drawImage(image, 0, 0, EDGE, EDGE)
    return groundFor(context.getImageData(0, 0, EDGE, EDGE).data)
  } catch {
    return null
  }
}

function knowsTheTheme(src: string): boolean {
  const svg = 'data:image/svg+xml;base64,'
  return (
    src.startsWith(svg) &&
    atob(src.slice(svg.length)).includes('prefers-color-scheme')
  )
}
