/**
 * The rules of `layer` in catalog.json (catalogue 13), in plain JS: where what a Box has `above` lies, where its `hover`
 * is, and the ink on a colour of the script's own (`Band.fill`). vectors/layer.json is made with them.
 */

/** Between the layer and the Box, and between the layer and the page's edges. */
export const GAP = 8
/** Under this there is no room over the Box, if there is more under it. */
export const LEAST = 120
/** How far over the Box's top its hover begins, and how far in from its end. */
export const HOVER = [16, 12]

const DARK = '#0A0A0A'
const LIGHT = '#FAFAFA'

/** `[r, g, b]`, 0 to 1, of #RRGGBB; null for anything else. */
const parts = (hex) =>
  typeof hex === 'string' && /^#[0-9a-f]{6}$/i.test(hex)
    ? [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
    : null

const luminance = (rgb) => {
  const [r, g, b] = rgb.map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

const contrast = (a, b) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)

/** The ink on `fill`: #0A0A0A or #FAFAFA, the one that is read better. null: `fill` is no colour, and the ground stays. */
export function inkOn(fill) {
  const rgb = parts(fill)
  if (!rgb) return null
  const ground = luminance(rgb)
  const [dark, light] = [DARK, LIGHT].map((ink) => contrast(ground, luminance(parts(ink))))
  return light > dark ? LIGHT : DARK
}

/**
 * Where the layer of a Box lies. `page`: how wide it is, and from where to where a layer may be, `[top, bottom]`: under
 * its title, over the keyboard. `box`: `[x, y, w, h]`, x from the page's start. `wants`: `[w, h]` of what is in the
 * layer, w null for the Box's. Returns `[x, y, w, h]`.
 */
export function placeAbove({ page, box, wants }) {
  const [x, y, w, h] = box
  const wide = Math.max(0, Math.min(wants[0] ?? w, page.width - 2 * GAP))
  const start = Math.max(GAP, Math.min(x, page.width - GAP - wide))
  const over = y - GAP - (page.top + GAP)
  const under = page.bottom - GAP - (y + h + GAP)
  if (over < LEAST && under > over) return [start, y + h + GAP, wide, Math.min(wants[1], under)]
  const tall = Math.min(wants[1], Math.max(0, over))
  return [start, y - GAP - tall, wide, tall]
}

/** The top of a Box's hover: `view`, the top edge of the List or the Scroll it is in. */
export const hoverTop = ({ box, view }) => Math.max(view, box[1] - HOVER[0])
