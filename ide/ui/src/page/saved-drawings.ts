/* What a drawing (SVG), or a finished page with one in it, comes to when a
   browser draws it, and whether it can be shown at once. Three thousand
   characters of parts that use parts can come to a billion elements, so only a
   drawing built as matplotlib and Graphviz build theirs is counted: any other
   waits for a click. It is read with the browser's own parser. Not every slow
   drawing is found here; what stops the page does so once (`PreviewGuard`).
   React-free. */

const SVG = 'http://www.w3.org/2000/svg'
const PART = /^#[\w.-]+$/
/** A picture or font in the file, as it stands after `data:`. A browser takes
    nothing for a drawing that does not call itself one. */
const EMBEDDED = /^(?:image(?:\/(?!svg)[\w.+-]+)?|font\/[\w.+-]+|application\/(?:x-)?font-[\w.+-]+)[;,]/i
const TYPED = /^(?:image|[\w.+-]+\/(?!svg)[\w.+-]+)[;,]/i
const ADDRESSES = new Set(['src', 'srcset', 'href', 'poster', 'background', 'data'])
/** Attributes that take a part, and those of them that a plain drawing uses. */
const STYLES = new Set(['style', 'fill', 'stroke', 'clip-path', 'filter', 'mask', 'cursor', 'marker', 'marker-start', 'marker-mid', 'marker-end'])
const PAINTS = new Set(['style', 'fill', 'stroke', 'clip-path'])
/** What the parts of a drawing may come to by being used again. */
const COPIES = 20_000

const SIZES = /\s(?:width|height)\s*=\s*["']([^"']*)["']/g

/** In a page an `<svg>` needs no namespaces and takes the width that is there.
    As an image it needs both, or a drawing from Mermaid has no width at all. */
export function asImage(drawing: string): string {
  const root = /<svg(?=[\s/>])[^<>]*/.exec(drawing)
  if (root === null) return drawing
  let tag = root[0]
  if (/\sxlink:/.test(drawing) && !/\sxmlns:xlink\s*=/.test(drawing)) tag = tag.replace('<svg', '<svg xmlns:xlink="http://www.w3.org/1999/xlink"')
  if (!/\sxmlns\s*=/.test(tag)) tag = tag.replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"')
  const [, , width = 0, height = 0] = (/\sviewBox\s*=\s*["']([^"']{1,200})["']/.exec(tag)?.[1] ?? '').trim().split(/[\s,]+/).map(Number)
  // `100%`, or no size at all.
  const relative = [...tag.matchAll(SIZES)].every(([, size = '']) => !/\d\s*[a-z]*$/i.test(size))
  if (width > 0 && height > 0 && relative) tag = tag.replace(SIZES, '').replace('<svg', `<svg width="${width}" height="${height}"`)
  return drawing.slice(0, root.index) + tag + drawing.slice(root.index + root[0].length)
}

/** The page or drawing, or null when it is none. Nothing in it runs or loads. */
export function parsed(source: string, type: 'text/html' | 'image/svg+xml'): Document | null {
  if (typeof DOMParser === 'undefined') return null
  const page = new DOMParser().parseFromString(source, type)
  return page.querySelector('parsererror') === null ? page : null
}

/** An icon has a few parts, and none is used again. */
const ICON_PARTS = 200
const DRAWN = /data:image\/svg\+xml((?:;[\w=-]+)*),([^"')\s]*)/gi

/** Whether every drawing that is written into an address or a style is as
    simple as an icon. */
function holdsIcons(value: string): boolean {
  const drawings = [...value.matchAll(DRAWN)]
  // One that is written in another way is not looked into. Without a type it is
  // text, and no drawing.
  const others = value.split(/data:/i).slice(1).filter((rest) => !TYPED.test(rest) && !/^[;,]/.test(rest))
  if (drawings.length < others.length) return false
  return drawings.every(([, how, bytes]) => {
    try {
      const drawing = parsed(/;base64$/i.test(how) ? atob(decodeURIComponent(bytes)) : decodeURIComponent(bytes), 'image/svg+xml')
      return drawing !== null && drawing.querySelectorAll('*').length <= ICON_PARTS && copiesOf(drawing, true) === 0
    } catch {
      return false
    }
  })
}

/** Whether a page without a drawing of its own has only icons in its pictures. */
const hasIconsOnly = (elements: Element[]) =>
  elements.every(
    (element) =>
      (element.localName !== 'style' || holdsIcons(element.textContent ?? '')) &&
      [...element.attributes].every(({ localName: name, value }) => !(ADDRESSES.has(name) || STYLES.has(name)) || holdsIcons(value)),
  )

/** What its parts come to by being used, in elements, or null when it has to
    wait. `alone`: an SVG file, and not a page with a drawing in it, whose policy
    keeps out whatever leads elsewhere. */
export function copiesOf(page: Document, alone: boolean): number | null {
  const elements = [...page.querySelectorAll('*')]
  if (page.getElementsByTagNameNS(SVG, 'svg').length === 0) return hasIconsOnly(elements) ? 0 : null
  const styles = new Map<Element, { name: string; style: string }[]>()
  for (const element of elements) {
    // A browser reads the text of a style without that of elements in it.
    if (element.localName === 'style' && element.children.length > 0) return null
    const own = element.localName === 'style' ? [{ name: 'sheet', style: element.textContent ?? '' }] : []
    for (const { localName: name, value } of element.attributes) {
      if (STYLES.has(name)) own.push({ name, style: value })
      else if (ADDRESSES.has(name) && !dataIsPlain(value)) return null
    }
    if (own.length > 0) styles.set(element, own)
  }
  const all = [...styles.values()].flat().map(({ style }) => style)
  if (!all.every((style) => dataIsPlain(style) && !spellsLetters(style))) return null
  if (all.some((style) => /(?:src|image|image-set|element|paint|type)\(|@import/i.test(style))) return null
  // Without an address in any style there is nothing that these could hide.
  if (all.some((style) => /url\(/i.test(style)) && all.some((style) => /\/\*|\\|--|var\(/i.test(style))) return null

  /** The names of the parts, and how often each is used. */
  const named = new Map<string, number>()
  const users = new Set<Element>()
  let sheets = false
  for (const element of elements) {
    const tag = element.localName
    if (/^(?:set|animate.*|link)$/i.test(tag)) return null
    if (tag === 'foreignObject' && [...element.getElementsByTagName('*')].some(({ localName }) => localName === 'svg' || localName === 'img')) return null
    const names: string[] = []
    // A link draws nothing; in a page it is a group by now.
    const links = (!alone && element.namespaceURI !== SVG) || ['a', 'g', 'tspan'].includes(tag)
    for (const { name, localName, value } of element.attributes) {
      if (name === 'xml:base') return null
      if (localName !== 'href' || links) continue
      if (PART.test(value)) names.push(value.slice(1))
      else if (tag !== 'image' || (alone && !/^data:/i.test(value))) return null
    }
    for (const { name, style } of styles.get(element) ?? []) {
      const parts = partsIn(style, name, alone)
      if (parts === null) return null
      if (name === 'sheet' && /url\(/i.test(style)) sheets = true
      names.push(...parts)
    }
    if (names.length > 0) users.add(element)
    for (const name of names) named.set(name, (named.get(name) ?? 0) + 1)
  }
  if (named.size === 0) return 0
  // A rule can hand its address to any element, also to one in a part.
  if (sheets) return null

  // No part that is used uses another, nor does anything around it.
  for (const user of users) {
    for (let part: Element | null = user; part; part = part.parentElement) if (named.has(part.id)) return null
  }
  let copies = 0
  for (const part of elements) {
    const times = named.get(part.id)
    if (times === undefined) continue
    for (let around = part.parentElement; around; around = around.parentElement) if (users.has(around)) return null
    copies += times * weightOf(part)
    if (copies > COPIES) return null
  }
  return Math.ceil(copies)
}

/** The elements of a part. A thousand characters of its text and paths count as
    one more. */
function weightOf(part: Element): number {
  const elements = [part, ...part.getElementsByTagName('*')]
  let characters = part.textContent?.length ?? 0
  for (const element of elements) for (const { value } of element.attributes) characters += value.length
  return elements.length + characters / 1_000
}

/** The parts that a style names, or null when an address in it is not written
    in one of the plain ways. */
function partsIn(style: string, name: string, alone: boolean): string[] | null {
  const parts: string[] = []
  const start = /url\(/gi
  let from = 0
  while (start.test(style)) {
    const at = start.lastIndex
    const before = style.slice(from, at - 4)
    const quote = style[at] === '"' || style[at] === "'" ? style[at] : ''
    const end = style.indexOf(`${quote})`, at + quote.length)
    const address = style.slice(at + quote.length, end)
    // A quote anywhere else could make a text of what looks like an address.
    if (end === -1 || /["'\s()]/.test(address) || /["']/.test(before)) return null
    if (PART.test(address)) {
      if (!PAINTS.has(name) || (name === 'style' && !/(?:^|[;\s])(?:fill|stroke|clip-path)\s{0,9}:\s{0,9}$/i.test(before.slice(-40)))) return null
      parts.push(address.slice(1))
    } else if (/^data:/i.test(address) ? !EMBEDDED.test(address.slice(5)) : alone || !/^(?:https?:\/\/|[\w./?=&-]+$)/i.test(address)) return null
    from = end + quote.length + 1
    start.lastIndex = from
  }
  return from > 0 && /["']/.test(style.slice(from)) ? null : parts
}

/** Every `data:` in it says plainly what it is, and none is a drawing. A
    browser drops blanks and line breaks inside an address. */
const dataIsPlain = (value: string) =>
  value
    .replace(/[\0-\x20]/g, '')
    .split(/data:/i)
    .slice(1)
    .every((rest) => TYPED.test(rest))

/** An escape in a style can spell an address. One for a character that no
    address has, as icon fonts use them, is fine. */
const spellsLetters = (style: string) =>
  [...style.matchAll(/\\([0-9a-f]{1,6})?/gi)].some(([, code]) => code === undefined || Number.parseInt(code, 16) < 128)

/** Whether a part of a formula is a link, as Firefox makes one of any. */
export const hasLinkedFormula = (page: Document) =>
  [...page.querySelectorAll('math, math *')].some((part) => [...part.attributes].some(({ name }) => /(?:^|:)href$/i.test(name)))
