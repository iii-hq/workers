/* The HTML that a notebook saved of an output, for a frame without scripts,
   links or network. React-free. */

import { copiesOf, hasLinkedFormula, parsed } from './saved-drawings'
import { count, PIECE_COST, textCost } from './view-cost'

/** Whatever can lead out of saved HTML, or run in it. */
export const OUTSIDE = /<(?:script|iframe|embed|object|audio|video)[\s/>]|\b(?:src|srcset|href|poster|background)\s*=(?!\s*["']?(?:data:image|#))|url\((?!\s*["']?(?:data:image|#))|@import/i

/** What does nothing without a script. */
export const BUTTONS = /<(?:button|input|select)[\s/>]|\sonclick\s*=/i

/** A picture that is in the HTML itself. */
export const hasPicture = (html: string) => /<svg[\s/>]|<img\s[^<>]*data:/i.test(html)

/** What a frame shows nothing of. */
const HIDDEN = /<(script|style|title|iframe|object|audio|video)\b[\s\S]*?(?:<\/\1\s*>|$)/gi

export function visibleText(html: string): string {
  return html.replace(HIDDEN, '').replace(/<[^<>]*>/g, '')
}

export interface FrameColors {
  dark: boolean
  ink: string
  panel: string
  edge: string
}

/* Tags that would lead out of the frame, and those that make text of what
   follows them.
   Every tag begins with `<name`, so renaming that is enough, wherever it
   stands; the text inside stays. */
const REACHING_TAGS = /<(\/?)(area|base|link|meta|form|iframe|frame|object|embed|portal|template|xmp|plaintext|textarea|noembed|noframes)(?=[\s/>])/gi
/** A link, and the one place where a drawing takes no group. */
const LINKS = /<(\/?)(a|text)(?=[\s/>]([^<>]*\/>)?)/gi

/** Tags that a parser opens again in every paragraph until they are closed:
    two hundred of them before 2,500 paragraphs make half a million elements.
    Under another name they are opened once, and look the same but for the
    colour of a `<font>` and the output's own styles. */
const REOPENED_TAGS = /<(\/?)(b|big|code|em|font|i|nobr|s|small|strike|strong|tt|u)(?=[\s/>])/gi
/** So many elements more are fine, and most outputs keep their tags. */
const REOPENED = 3_000

/** The most elements that reopened tags can add: each of them again for every
    tag and every text between two. */
const reopened = (html: string) => (html.match(REOPENED_TAGS)?.length ?? 0) * (2 * count(html, '<') + 1)

/** A cell over many columns or rows takes the room of as many cells. A value
    that is not plainly a number counts as the largest. */
const SPAN = /(col|row|\s)span\s*=\s*(?:["']\s*)?(\d*)([^\s"'>]?)/gi
/** A browser's own limit. */
const MOST_COLUMNS = 1_000

function spans(html: string): number {
  // No cell reaches past the last row, whatever it says.
  const rows = html.match(/<tr[\s/>]/gi)?.length ?? 0
  let cells = 0
  for (const [, side, digits, rest] of html.matchAll(SPAN)) {
    const most = side.toLowerCase() === 'row' ? rows : MOST_COLUMNS
    cells += digits === '' || rest === '&' ? most : Math.min(most, Number(digits))
  }
  return cells
}

/** A picture's own bytes: nothing of them is laid out. */
const PICTURE_BYTES = /(<img(?=\s)[^<>]{0,500}?\ssrc\s*=\s*["']?data:image\/[\w.+-]+;base64,)[A-Za-z0-9+/=]+/gi

/** What drawing saved HTML takes. Every `<` counts, because a closing tag that
    closes nothing can be an element too. */
export function htmlCost(html: string): number {
  const again = reopened(html)
  const elements = count(html, '<') + spans(html) + (again > REOPENED ? 0 : again)
  return Math.max(PIECE_COST, elements) + textCost(html.replace(PICTURE_BYTES, '$1').length)
}

/** Saved HTML of more than this is not shown: it leaves a view room for the
    code above it. */
const HTML_COST = 32_000

export interface SavedFrame {
  /** The whole page, but for the colours: see `withColours`. */
  page: string
  height: number
  cost: number
  /** What the drawings in it come to besides, or null when they have to wait:
      see `saved-drawings.ts`. */
  copies: number | null
}

/** Saved HTML as the page of a `sandbox=""` frame, or null when it is too much
    for one or a formula in it could lead away. The finished page is looked at,
    and nothing in it changes after that but its colours. */
export function savedFrame(html: string): SavedFrame | null {
  const cost = htmlCost(html)
  if (cost > HTML_COST) return null
  let body = inertTags(html)
  // In Firefox any part of a formula can be a link. Without `<math>` around
  // them its parts are plain text.
  if (/<math[\s/>]/i.test(body) && /href/i.test(body)) {
    const formula = parsed(framePage(body), 'text/html')
    if (formula === null || hasLinkedFormula(formula)) body = body.replace(/<(\/?)math(?=[\s/>])/gi, '<$1off-math')
  }
  const page = framePage(body)
  const frame = { page, height: frameHeight(html), cost, copies: 0 }
  // A picture in it can be a drawing too, and its address can be written in
  // escapes, or over several lines.
  const written = body.replace(PICTURE_BYTES, '$1').replace(/[\t\n\r]/g, '')
  if (!/<math[\s/>]|svg|&|\\/i.test(written)) return frame
  const tree = parsed(page, 'text/html')
  if (tree !== null && hasLinkedFormula(tree)) return null
  return { ...frame, copies: tree === null ? null : copiesOf(tree, false) }
}

function inertTags(html: string): string {
  let inText = false
  // As a group the parts of a linked node in a drawing stay; in HTML either
  // name means nothing.
  const unlinked = html.replace(LINKS, (tag, close: string, name: string, closed?: string) => {
    if (name.toLowerCase() === 'a') return `<${close}${inText ? 'tspan' : 'g'}`
    inText = close === '' && closed === undefined
    return tag
  })
  const inert = unlinked.replace(REACHING_TAGS, '<$1off-$2')
  return reopened(html) > REOPENED ? inert.replace(REOPENED_TAGS, '<$1is-$2') : inert
}

/** Stands in the page's own style, before anything of the file. */
const COLOURS = 'colours { }'

export function withColours(page: string, { dark, ink, panel, edge }: FrameColors): string {
  return page.replace(
    COLOURS,
    () => `:root { color-scheme: ${dark ? 'dark' : 'light'}; } body { background: ${panel}; color: ${ink}; } th, td { border-bottom-color: ${edge}; }`,
  )
}

function framePage(body: string): string {
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'"><style>
body { margin: 0; padding: 12px; font: 13px/1.5 system-ui, sans-serif; }
audio, video { display: none; }
table { border: 0; border-collapse: collapse; font-variant-numeric: tabular-nums; }
th, td { padding: 4px 12px; border: 0; border-bottom: 1px solid; text-align: right; }
img, svg { max-width: 100%; }
img:not([src^="data" i], [srcset^="data" i]) { display: none; }
is-b, is-strong { font-weight: 600; }
is-i, is-em { font-style: italic; }
is-u { text-decoration: underline; }
is-s, is-strike { text-decoration: line-through; }
is-code, is-tt { font-family: ui-monospace, monospace; }
is-big { font-size: larger; }
is-small { font-size: smaller; }
is-nobr { white-space: nowrap; }
${COLOURS}
</style></head><body>${body}</body></html>`
}

/** Tags with a line of their own. */
const BLOCK =
  /^(?:address|article|aside|blockquote|br|caption|center|dd|details|div|dl|dt|fieldset|figcaption|figure|footer|h[1-6]|header|hr|legend|li|main|nav|ol|p|pre|section|summary|ul)$/

/** A frame without scripts cannot say how tall it is: a guess from its rows
    and lines. What does not fit scrolls, and the frame can be pulled taller. */
export function frameHeight(html: string): number {
  if (hasPicture(html)) return 420
  let height = 26
  let inPre = 0
  /** Text since the last block began or ended: a line, once the next does. */
  let line = false
  for (const [part, close, tag] of html.replace(HIDDEN, '').matchAll(/<(\/?)([a-z][\w-]*)[^<>]*>?|[^<]+|</gi)) {
    if (tag === undefined) {
      line ||= part.trim() !== ''
      if (inPre > 0) height += 20 * (part.split('\n').length - 1)
      continue
    }
    const name = tag.toLowerCase()
    if (name === 'pre') {
      inPre = Math.max(0, inPre + (close ? -1 : 1))
      // Its lines were counted where they break.
      if (close) line = false
    }
    if (name === 'tr' && !close) height += 29
    if (name === 'td' || name === 'th') line = false
    else if (BLOCK.test(name)) {
      if (line) height += 24
      line = false
    }
  }
  return Math.min(480, Math.max(56, height))
}
