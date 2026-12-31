/**
 * The marks around what is written: `**bold**`, `> a quote`. Each is put where the selection is, and pressed once more
 * it is taken away. Pure functions of the text and the selection; the field shows what comes out.
 */

export interface Written {
  text: string
  from: number
  to: number
}

export type Mark = 'bold' | 'italic' | 'strike' | 'code' | 'block' | 'quote' | 'list' | 'numbers' | 'link'

/** The marks within a line, as the page reads them (parse.ts): what is found has the mark at both ends. */
const AROUND = {
  bold: { put: '**', find: /\*\*(?!\s)[^\n]+?(?<!\s)\*\*/gu },
  italic: {
    put: '_',
    find: /(?<![\p{L}\p{N}_])_(?![\s_])[^_\n]+?_(?![\p{L}\p{N}_])|(?<![\p{L}\p{N}*])\*(?![\s*])[^*\n]+?\*(?![\p{L}\p{N}*])/gu,
  },
  strike: { put: '~~', find: /~~(?!\s)[^\n]+?(?<!\s)~~/gu },
  code: { put: '`', find: /(?<!`)`(?!`)[^`\n]+`(?!`)/gu },
} as const
type Around = keyof typeof AROUND
const isAround = (mark: Mark): mark is Around => mark in AROUND

const ITEM = /^(\s*)(?:[-*•]|\d{1,9}[.)])\s+/
const LINES = {
  quote: { has: /^\s*> ?/, put: () => '> ' },
  list: { has: /^\s*[-*•]\s+/, put: () => '- ' },
  numbers: { has: /^\s*\d{1,9}[.)]\s+/, put: (n: number) => `${n}. ` },
} as const
type Lines = keyof typeof LINES
const isLines = (mark: Mark): mark is Lines => mark in LINES

const LINK = /\[([^\]\n]*)\]\(([^)\s]*)\)/g

interface Span {
  from: number
  to: number
}

const lineStart = (text: string, at: number) => text.lastIndexOf('\n', at - 1) + 1
const lineEnd = (text: string, at: number) => {
  const end = text.indexOf('\n', at)
  return end < 0 ? text.length : end
}

/** The part of the line with this mark that the selection is in, marks included. */
function spanAt({ text, from, to }: Written, find: RegExp, size: number): Span | null {
  const start = lineStart(text, from)
  const end = lineEnd(text, from)
  if (to > end) return null
  for (const found of text.slice(start, end).matchAll(find)) {
    const span = { from: start + found.index, to: start + found.index + found[0].length }
    // Inside, or the whole of it with its marks.
    if ((from >= span.from + size && to <= span.to - size) || (from === span.from && to === span.to)) return span
  }
  return null
}

/** The block of code the line is in: the lines with its marks, from the first to the last letter. */
function fenceAt(text: string, at: number): { open: Span; close: Span | null } | null {
  let open: Span | null = null
  let start = 0
  for (const line of text.split('\n')) {
    const span = { from: start, to: start + line.length }
    if (/^\s*(?:```|~~~)/.test(line)) {
      if (!open) open = span
      else if (at >= open.from && at <= span.to) return { open, close: span }
      else open = null
    }
    start = span.to + 1
  }
  return open && at >= open.from ? { open, close: null } : null
}

/** An empty line between two others is no item. */
const allHave = (lines: string[], mark: Lines) => {
  const written = lines.filter((line) => line.trim() !== '')
  return written.length > 0 && written.every((line) => LINES[mark].has.test(line))
}

const linesOf = ({ text, from, to }: Written): Span => ({ from: lineStart(text, from), to: lineEnd(text, to) })

/** Which marks the selection is in. */
export function marksAt(written: Written): ReadonlySet<Mark> {
  const { text, from } = written
  if (fenceAt(text, from)) return new Set<Mark>(['block'])
  const on = new Set<Mark>()
  for (const mark of Object.keys(AROUND) as Around[]) {
    if (spanAt(written, AROUND[mark].find, AROUND[mark].put.length)) on.add(mark)
  }
  const at = linesOf(written)
  const lines = text.slice(at.from, at.to).split('\n')
  for (const mark of Object.keys(LINES) as Lines[]) {
    if (allHave(lines, mark)) on.add(mark)
  }
  if (spanAt(written, LINK, 0)) on.add('link')
  return on
}

const cut = (text: string, from: number, to: number, put = '') => text.slice(0, from) + put + text.slice(to)

function around(written: Written, mark: Around): Written {
  const { text, from, to } = written
  const { find, put } = AROUND[mark]
  const size = put.length
  const span = spanAt(written, find, size)
  if (span) {
    const inner = text.slice(span.from + size, span.to - size)
    const back = (at: number) => Math.min(Math.max(at - size, span.from), span.from + inner.length)
    return { text: cut(text, span.from, span.to, inner), from: back(from), to: back(to) }
  }
  // Pressed twice in a row, also where it is not read as a mark: with nothing in it, or inside of a word.
  if (from >= size && text.slice(from - size, from) === put && text.slice(to, to + size) === put) {
    return { text: cut(text, from - size, to + size, text.slice(from, to)), from: from - size, to: to - size }
  }
  // A mark holds on to a word, never to a space, and ends with its line.
  let at = from
  let end = to
  const out = text
    .slice(from, to)
    .split('\n')
    .map((line, i, all) => {
      const [, before, words, after] = line.match(/^(\s*)([\s\S]*?)(\s*)$/) as RegExpMatchArray
      if (!words && all.length > 1) return line
      if (i === 0) at = from + before.length + size
      if (i === all.length - 1) end = -after.length - size
      return `${before}${put}${words}${put}${after}`
    })
    .join('\n')
  return {
    text: cut(text, from, to, out),
    from: Math.min(at, from + out.length),
    to: end < 0 ? from + out.length + end : from + out.length,
  }
}

function lines(written: Written, mark: Lines): Written {
  const { text, from, to } = written
  const at = linesOf(written)
  const before = text.slice(at.from, at.to).split('\n')
  const { has, put } = LINES[mark]
  const off = allHave(before, mark)
  let n = 0
  const after = before.map((line) => {
    if (off) return line.replace(has, '')
    if (!line.trim() && before.length > 1) return mark === 'quote' ? '>' : line
    n += 1
    return put(n) + (mark === 'quote' ? line : line.replace(ITEM, ''))
  })
  const out = after.join('\n')
  // One line: the caret stays at its letter. More: they stay selected, for the next mark.
  const moved = (after[0]?.length ?? 0) - (before[0]?.length ?? 0)
  const next = cut(text, at.from, at.to, out)
  if (before.length === 1) {
    const back = (x: number) => Math.min(Math.max(x + moved, at.from), at.from + out.length)
    return { text: next, from: back(from), to: back(to) }
  }
  return { text: next, from: at.from, to: at.from + out.length }
}

function block(written: Written): Written {
  const { text, from } = written
  const fence = fenceAt(text, from)
  if (fence) {
    const { open, close } = fence
    const inner = text.slice(
      Math.min(open.to + 1, text.length),
      close ? Math.max(open.to, close.from - 1) : text.length,
    )
    const end = close?.to ?? text.length
    return { text: cut(text, open.from, end, inner), from: open.from, to: open.from + inner.length }
  }
  const at = linesOf(written)
  const inner = text.slice(at.from, at.to)
  const start = at.from + 4
  return {
    text: cut(text, at.from, at.to, `\`\`\`\n${inner}\n\`\`\``),
    from: start,
    to: start + inner.length,
  }
}

function link(written: Written): Written {
  const { text, from, to } = written
  const span = spanAt(written, LINK, 0)
  if (span) {
    const label = text.slice(span.from, span.to).replace(LINK, '$1')
    return { text: cut(text, span.from, span.to, label), from: span.from, to: span.from + label.length }
  }
  const words = text.slice(from, to).replace(/\s*\n\s*/g, ' ')
  if (/^https?:\/\/\S+$/.test(words)) {
    return { text: cut(text, from, to, `[](${words})`), from: from + 1, to: from + 1 }
  }
  const out = cut(text, from, to, `[${words}](https://)`)
  // What is missing comes next: the words, or where they lead.
  if (!words) return { text: out, from: from + 1, to: from + 1 }
  const address = from + words.length + 3
  return { text: out, from: address, to: address + 'https://'.length }
}

/** Puts a mark where the selection is, or takes it away. */
export function format(written: Written, mark: Mark): Written {
  if (isAround(mark)) return around(written, mark)
  if (isLines(mark)) return lines(written, mark)
  return mark === 'block' ? block(written) : link(written)
}

/** A new line in a list goes on with the list; one in an item without words ends it. Null: it is a line as any. */
export function newLine({ text, from, to }: Written): Written | null {
  if (from !== to || fenceAt(text, from)) return null
  const start = lineStart(text, from)
  const line = text.slice(start, lineEnd(text, from))
  const mark = line.match(/^(\s*)(?:([-*•])|(\d{1,9})([.)]))(\s+)/)
  if (!mark || from < start + mark[0].length) return null
  if (line.length === mark[0].length) {
    return { text: cut(text, start, start + line.length), from: start, to: start }
  }
  const [, before, dot, number, after, space] = mark
  const put = `\n${before}${dot ?? `${Number(number) + 1}${after}`}${space}`
  return { text: cut(text, from, to, put), from: from + put.length, to: from + put.length }
}

/** The keys with ⌘ or Ctrl, by where they are on the keyboard: with Shift, a 7 is another letter on each. */
export function markOfKey(e: { code: string; key: string; shiftKey: boolean }): Mark | null {
  const key = e.key.toLowerCase()
  // Code had this one alone before.
  if (!e.shiftKey) return key === 'b' ? 'bold' : key === 'i' ? 'italic' : key === 'e' ? 'code' : null
  if (key === 'x') return 'strike'
  if (key === 'c') return 'code'
  return e.code === 'Digit9' ? 'quote' : e.code === 'Digit8' ? 'list' : e.code === 'Digit7' ? 'numbers' : null
}
