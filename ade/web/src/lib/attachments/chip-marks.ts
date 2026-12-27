/**
 * Chips inside a sent message's Markdown.
 *
 * The text knows a chip only by its offset, and Markdown moves everything. So
 * a mark of two private-use characters goes into the text at the chip's place
 * before it is parsed, and `rehypeChipMarks` turns each into an element that
 * `markdown.tsx` draws as the chip.
 */

import type { Element, Root, RootContent, Text } from 'hast'

export const OPEN = '\uE000'
export const CLOSE = '\uE001'
const MARK = /\uE000(\d+)\uE001/g
/** The same two characters in the text itself, also as HTML writes them. */
const OWN = /[\uE000\uE001]|&#(?:x0*e00[01]|0*5734[45]);/gi

export const CHIP_MARK_CLASS = 'placed-chip'

/** What makes a line a heading, list item, quote or fence. */
const BLOCK_START = /^[ \t]*(?:#{1,6}\s|[-*+]\s|\d+[.)]\s|>|```|~~~)/
const BLANK = /^[ \t]*(?:\n|$)/
/** A line that a chip behind it would break: a fence, a rule or HTML. */
const WHOLE_LINE =
  /^(?:[\s>]*(?:```|~~~)| {0,3}(?:([-*_])(?: *\1){2,} *$|<\/?[a-z!]))/i
const TABLE_ROW = /^ {0,3}\|.*\| *$/
/** The row that makes a table: a chip there goes into the header above. */
const DELIMITER_ROW = /^ {0,3}\|[ :|-]*-[ :|-]*(?:\n|$)/
/** Behind these a chip needs a space: an address, and bold like `**So:**`. */
const NEEDS_SPACE = /(?:(?:https?:\/\/|www\.)\S+|[^\s\w*_~][*_~]+)$/i
const GAP = '\n\n'

/**
 * `text` with a mark for the chip at each offset, numbered by its index. Only
 * a chip makes a mark: the text's own characters of that kind are left out.
 *
 * The mark must not change what the words around it are. So a chip on a line of
 * its own, or beside a heading, a list, a fence or HTML, gets a paragraph, and
 * one beside a table row goes into the row. One at the start or the end gets
 * back the space the message lost there.
 */
export function markChips(
  text: string,
  places: ReadonlyArray<{ index: number; offset: number }>,
): string {
  let out = ''
  let cursor = 0
  const words = (to?: number) => text.slice(cursor, to).replace(OWN, '')
  for (const { index, offset } of [...places].sort(
    (a, b) => a.offset - b.offset || a.index - b.index,
  )) {
    const at = Math.min(offset, text.length)
    const line = text.slice(text.lastIndexOf('\n', at - 1) + 1, at)
    const rest = text.slice(at)
    const starts = line.trim() === ''
    const mark = `${OPEN}${index}${CLOSE}`
    out += words(at)
    cursor = at
    const insert = (to: number) => {
      out = `${out.slice(0, to)}${mark}${out.slice(to)}`
    }
    const row = /^[ \t]*\|/.exec(rest)
    if (DELIMITER_ROW.test(line) || (starts && DELIMITER_ROW.test(rest))) {
      insert(out.lastIndexOf('|', out.length - line.length - 2))
    } else if (TABLE_ROW.test(line)) {
      insert(out.lastIndexOf('|'))
    } else if (starts && row) {
      out += `|${mark}`
      cursor += row[0].length
    } else if (
      WHOLE_LINE.test(line) ||
      (starts && (BLOCK_START.test(rest) || BLANK.test(rest)))
    ) {
      // Two chips on one line share the paragraph.
      const shared = out.trimEnd()
      out = `${shared.endsWith(CLOSE) ? `${shared} ` : out + GAP}${mark}${GAP}`
    } else {
      const apart = at === text.length || NEEDS_SPACE.test(out)
      out += `${apart && /\S$/.test(out) ? ' ' : ''}${mark}`
      if (at === 0 && /^\S/.test(text)) out += ' '
    }
  }
  return out + words()
}

const chip = (index: string): Element => ({
  type: 'element',
  tagName: 'span',
  properties: { className: [CHIP_MARK_CLASS] },
  children: [{ type: 'text', value: index }],
})

function splitMarks(value: string): Array<Text | Element> {
  return value
    .split(MARK)
    .map((part, i): Text | Element =>
      i % 2 === 1 ? chip(part) : { type: 'text', value: part },
    )
    .filter((part) => part.type !== 'text' || part.value !== '')
}

/** Take every mark out of `node` and return its chips. */
function takeMarks(node: Element): Element[] {
  const chips: Element[] = []
  for (const child of node.children) {
    if (child.type === 'text') {
      child.value = child.value.replace(MARK, (_, index: string) => {
        chips.push(chip(index))
        return ''
      })
    } else if (child.type === 'element') {
      chips.push(...takeMarks(child))
    }
  }
  return chips
}

/** A chip can't stand in code or in a link: it goes in front of them. */
const WHOLE = new Set(['code', 'pre', 'a'])

function walk(node: Root | Element): void {
  const children = node.children as RootContent[]
  for (let i = 0; i < children.length; i++) {
    const child = children[i]
    let parts: RootContent[] | null = null
    if (child.type === 'text' && child.value.includes(OPEN)) {
      parts = splitMarks(child.value)
    } else if (child.type === 'element') {
      if (WHOLE.has(child.tagName)) parts = [...takeMarks(child), child]
      else walk(child)
    } else if ('value' in child && child.value.includes(OPEN)) {
      // HTML, which is drawn as written.
      const html: Element = {
        ...chip(''),
        children: [{ type: 'text', value: child.value }],
      }
      parts = [...takeMarks(html), child]
      child.value = child.value.replace(MARK, '')
    }
    if (!parts) continue
    children.splice(i, 1, ...parts)
    i += parts.length - 1
  }
}

export function rehypeChipMarks() {
  return (tree: Root) => walk(tree)
}
