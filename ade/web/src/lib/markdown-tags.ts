import type { Element, ElementContent, Root, RootContent } from 'hast'

/**
 * The HTML tags a reply may use where Markdown has no sign for it: a line
 * break in a table cell, a raised number, a part that folds. Only these, and
 * never with an attribute, so nothing in a reply reaches the page as HTML:
 * every other tag stays the text it was written as. In a block of HTML that
 * goes for all of a comment, a `<pre>` or another tag's attribute too.
 */
const PARTS =
  /<(\/?)(br|b|strong|i|em|u|mark|code|kbd|sub|sup|details|summary)\s*(\/?)>|<!--[\s\S]*?(?:-->|$)|<(pre|script|style|textarea)\b[\s\S]*?(?:<\/\4\s*>|$)|<[a-z/!?](?:"[^"]*(?:"|$)|'[^']*(?:'|$)|[^'">])*(?:>|$)/gi

/** No reply nests deeper; a longer row of open tags stays text. */
const DEEPEST = 20

/** `home`: the paragraph a closing tag ended, where it goes back to if it closes
 *  nothing, with the words that stood behind it (`rest`). */
type Tag = {
  tag: string
  close: boolean
  written: string
  home?: Element
  rest?: Element
}
type Piece = RootContent | Tag
type Open = { tag: string; written: string; inside: RootContent[] }

const text = (value: string): RootContent => ({ type: 'text', value })
const element = (tagName: string, children: RootContent[]): Element => ({
  type: 'element',
  tagName,
  properties: {},
  children: children as ElementContent[],
})
const isBlank = (node: RootContent) =>
  node.type === 'text' && node.value.trim() === ''

/** The listed tags in a piece of HTML and the text between them; empty when it has none. */
function piecesOf(value: string): Piece[] {
  const pieces: Piece[] = []
  let from = 0
  for (const match of value.matchAll(PARTS)) {
    if (!match[2]) continue
    if (match.index > from) pieces.push(text(value.slice(from, match.index)))
    from = match.index + match[0].length
    const tag = match[2].toLowerCase()
    if (tag === 'br') pieces.push(element('br', []))
    else if (match[3]) pieces.push(text(match[0]))
    else pieces.push({ tag, close: match[1] === '/', written: match[0] })
  }
  if (from > 0 && from < value.length) pieces.push(text(value.slice(from)))
  return pieces
}

/** Pair the tags among one element's children; one without its partner stays text. */
function pair(pieces: Piece[], foldable: boolean): RootContent[] {
  const done: RootContent[] = []
  const open: Open[] = []
  const into = () => open.at(-1)?.inside ?? done
  /** Give up on the innermost open tag: its text, then what followed it. */
  const drop = () => {
    const last = open.pop()
    if (!last) return
    const first = last.inside.find((node) => !isBlank(node))
    if (
      last.tag === 'details' &&
      first?.type === 'element' &&
      first.tagName === 'summary'
    ) {
      // A fold that isn't closed (yet) shows what is in it. Closed, it folds.
      const fold = element('details', last.inside)
      fold.properties = { open: true }
      into().push(fold)
      return
    }
    const outer = into()
    outer.push(text(last.written))
    for (const node of last.inside) outer.push(node)
  }
  for (const piece of pieces) {
    if (!('tag' in piece)) {
      into().push(piece)
      continue
    }
    const { tag, close, written, home, rest } = piece
    const fits =
      tag === 'details'
        ? foldable
        : tag !== 'summary' || open.at(-1)?.tag === 'details'
    if (!close && fits && open.length < DEEPEST) {
      open.push({ tag, written, inside: [] })
    } else if (close && open.some((entry) => entry.tag === tag)) {
      while (open.at(-1)?.tag !== tag) drop()
      const last = open.pop()
      if (last) into().push(element(tag, last.inside))
      if (rest) into().push(rest)
    } else if (home) {
      home.children.push(text(written) as ElementContent)
      for (const node of rest?.children ?? []) home.children.push(node)
    } else into().push(text(written))
  }
  while (open.length > 0) drop()
  return done
}

/** Take a `</details>` and what is behind it out of a paragraph: the fold it
 *  closes began outside. */
function foldEndOf(node: Element): Tag | null {
  if (node.tagName !== 'p') return null
  const isRaw = (child: ElementContent, tag: RegExp) =>
    child.type === 'raw' && tag.test(child.value)
  if (node.children.some((child) => isRaw(child, /^<details\s*>$/i)))
    return null
  const at = node.children.findIndex((child) =>
    isRaw(child, /^<\/details\s*>$/i),
  )
  const end = node.children[at]
  if (end?.type !== 'raw') return null
  const behind = node.children.splice(at).slice(1)
  const tag: Tag = {
    tag: 'details',
    close: true,
    written: end.value,
    home: node,
  }
  if (behind.some((child) => !isBlank(child))) tag.rest = element('p', behind)
  return tag
}

/** Draw the tags above; `raw` is what the Markdown parser found as HTML. */
export function rehypeTags() {
  const walk = (node: Root | Element) => {
    let found = false
    const pieces: Piece[] = []
    for (const child of node.children as RootContent[]) {
      const parts = child.type === 'raw' ? piecesOf(child.value) : []
      for (const part of parts) pieces.push(part)
      if (parts.length > 0) found = true
      else pieces.push(child)
      if (child.type !== 'element') continue
      const end = foldEndOf(child)
      walk(child)
      if (end?.rest) walk(end.rest)
      if (end) {
        found = true
        pieces.push(end)
      }
    }
    // A fold is a block: inside a line of prose it has no place.
    const line = node.type === 'element' && /^(p|h\d)$/.test(node.tagName)
    if (found) node.children = pair(pieces, !line) as ElementContent[]
  }
  return (tree: Root) => walk(tree)
}
