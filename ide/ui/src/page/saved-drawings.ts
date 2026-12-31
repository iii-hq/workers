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

/** An icon is small, has a few parts, and none is used again. */
const ICON_CHARS = 10_000
const ICON_PARTS = 200
/** The parameters are only those that change nothing about its bytes: read in
    another character set, a comment can be a drawing. */
const DRAWING = /^data:image\/svg\+xml(?:;(?:charset=)?(?:utf-?8|us-ascii))*(;base64)?,([\s\S]*)$/i
const OTHER_BYTES = /<\?xml[^>]*\sencoding\s*=\s*["'](?!(?:utf-8|us-ascii)["'])/i

/** The parts of the icon at an address, or null for any other drawing. */
function iconParts(address: string): number | null {
  const [, isBase64, bytes = ''] = DRAWING.exec(address) ?? []
  if (bytes === '' || bytes.length > 3 * ICON_CHARS) return null
  try {
    const text = decodeURIComponent(bytes)
    const source = isBase64 ? atob(text) : text
    const drawing = OTHER_BYTES.test(source) ? null : parsed(source, 'image/svg+xml')
    const parts = drawing?.querySelectorAll('*').length ?? 0
    return drawing !== null && parts <= ICON_PARTS && copiesOf(drawing, true) === 0 ? parts : null
  } catch {
    return null
  }
}

const ESCAPE = /\\(?:([0-9a-f]{1,6})[\t\n ]?|([\s\S]))/gi
const unescaped = (text: string) =>
  text.replace(ESCAPE, (_, code?: string, char?: string) => {
    const point = code === undefined ? 0 : Number.parseInt(code, 16)
    return char ?? (point > 0 && point < 0x110000 ? String.fromCodePoint(point) : '')
  })

/** A comment, a string, a name with the `(` behind it, or any other character:
    each begins where the last one ends, as in a browser. */
const STYLE_TOKEN = /\/\*[\s\S]*?(?:\*\/|$)|"((?:[^"\\\n\r\f]|\\[\s\S])*)"?|'((?:[^'\\\n\r\f]|\\[\s\S])*)'?|((?:[\w-]|[^\0-\x7f]|\\(?:[0-9a-f]{1,6}[\t\n ]?|[^\n\r\f]))+)(\(?)|[\s\S]/gi
/** An address without quotes. */
const BARE = /\s*(?!["'\s])((?:[^)\\]|\\[\s\S])*)\)?/y

/** Every string and address in a style. */
function* addressesIn(style: string): Generator<string> {
  STYLE_TOKEN.lastIndex = 0
  for (let token = STYLE_TOKEN.exec(style); token !== null; token = STYLE_TOKEN.exec(style)) {
    const [, double, single, name, opens] = token
    if (double !== undefined || single !== undefined) yield unescaped(double ?? single)
    else if (opens && unescaped(name).toLowerCase() === 'url') {
      const from = STYLE_TOKEN.lastIndex
      BARE.lastIndex = from
      const bare = BARE.exec(style)
      if (bare === null) continue
      yield unescaped(bare[1])
      STYLE_TOKEN.lastIndex = BARE.lastIndex
    }
  }
}

/** The addresses in a `srcset`, each with its size behind it. */
const inSet = (value: string) =>
  value.split(/[\t\n\f\r ]+/).map((word) => {
    let end = word.length
    while (word[end - 1] === ',') end--
    return word.slice(Math.max(0, word.search(/data:/i)), end)
  })

const IS_DRAWING = /^data:image\/svg/i
/** The drawings that are written anywhere in a text. */
const drawingsIn = (text: string) => text.replace(/[\0-\x20]/g, '').match(/data:image\/svg/gi)?.length ?? 0

/** What the drawings in the pictures of a page come to that has none of its
    own, or null when one of them is no icon. */
function iconsIn(elements: Element[]): number | null {
  let sum = 0
  /** Whether the pictures at these addresses can be shown at once. `text` is what
      they were read from: when it has more drawings than were found, a browser
      may read it in another way. */
  const areFine = (addresses: Iterable<string>, text: string): boolean => {
    let looked = 0
    for (const address of addresses) {
      // As a browser takes it: without blanks around it and line breaks in it.
      const plain = address.replace(/^[\0-\x20]+/, '').replace(/[\t\n\r]/g, '')
      if (!/^data:/i.test(plain) || TYPED.test(plain.slice(5)) || /^[;,]/.test(plain.slice(5))) continue
      const parts = iconParts(plain)
      sum += parts ?? 0
      if (parts === null || sum > COPIES) return false
      if (IS_DRAWING.test(plain)) looked++
    }
    return drawingsIn(text) <= looked
  }
  const styleIsFine = (style: string) => areFine(addressesIn(style), unescaped(style.replace(/\\(?:\r\n|[\n\r\f])/g, '')))
  for (const element of elements) {
    if (element.localName === 'style' && !styleIsFine(element.textContent ?? '')) return null
    for (const { localName: name, value } of element.attributes) {
      if (STYLES.has(name) && !styleIsFine(value)) return null
      if (name === 'srcset' ? !areFine(inSet(value), value) : ADDRESSES.has(name) && !areFine([value], value)) return null
    }
  }
  return sum
}

/** What its parts come to by being used, in elements, or null when it has to
    wait. `alone`: an SVG file, and not a page with a drawing in it, whose policy
    keeps out whatever leads elsewhere. */
export function copiesOf(page: Document, alone: boolean): number | null {
  // `<?xml-stylesheet ?>` hands its rules to any part.
  if ([...page.childNodes].some(({ nodeType }) => nodeType === Node.PROCESSING_INSTRUCTION_NODE)) return null
  const elements = [...page.querySelectorAll('*')]
  if (page.getElementsByTagNameNS(SVG, 'svg').length === 0) return iconsIn(elements)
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
  // Each element is looked at once, however deep the drawing is.
  const around = (start: Element | null, seen: Set<Element>, hit: (element: Element) => boolean) => {
    for (let at = start; at && !seen.has(at); at = at.parentElement) {
      if (hit(at)) return true
      seen.add(at)
    }
    return false
  }
  const aboveUsers = new Set<Element>()
  for (const user of users) if (around(user, aboveUsers, ({ id }) => named.has(id))) return null
  const aboveParts = new Set<Element>()
  let copies = 0
  for (const part of elements) {
    const times = named.get(part.id)
    if (times === undefined) continue
    if (around(part.parentElement, aboveParts, (element) => users.has(element))) return null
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
