/**
 * A small CommonMark + GFM parser for the Markdown node: text in, a tree of
 * blocks and inlines out (React draws it, so nothing here is HTML and raw
 * HTML stays text). Covered: ATX and setext headings, paragraphs, soft and
 * hard breaks, emphasis and strong (`*`, `_`, CommonMark's delimiter rules),
 * ~~strikethrough~~, code spans, fenced and indented code blocks,
 * blockquotes (with lazy lines), bullet and ordered lists (nested, tight or
 * loose, a start number), GFM task items, GFM tables with alignment,
 * thematic breaks, inline links and images, reference links (one-line
 * definitions), autolinks (`<https://…>`, `<a@b.c>`) and GFM's bare URLs
 * (`https://…`, `www.…`), backslash escapes and entities. Not covered: raw
 * HTML (text), footnotes, multi-line link reference definitions.
 */

// ── The tree ─────────────────────────────────────────────────────────────────

export type Inline =
  | { type: 'text'; text: string }
  | { type: 'code'; text: string }
  | { type: 'break' }
  | { type: 'softbreak' }
  | { type: 'em' | 'strong' | 'del'; children: Inline[] }
  | { type: 'link'; href: string; title: string | null; children: Inline[] }
  | { type: 'image'; href: string; title: string | null; alt: string }

export type Align = 'left' | 'center' | 'right' | null

export interface ListItem {
  /** A GFM task item's box (true checked, false empty); null for a plain item. */
  checked: boolean | null
  children: Block[]
}

export type Block =
  | { type: 'heading'; level: 1 | 2 | 3 | 4 | 5 | 6; children: Inline[] }
  | { type: 'paragraph'; children: Inline[] }
  | { type: 'code'; lang: string | null; text: string }
  | { type: 'quote'; children: Block[] }
  | { type: 'list'; ordered: boolean; start: number; tight: boolean; items: ListItem[] }
  | { type: 'table'; align: Align[]; head: Inline[][]; rows: Inline[][][] }
  | { type: 'rule' }

/** Markdown text as blocks. */
export function parseMarkdown(text: string): Block[] {
  const refs: Refs = new Map()
  const lines = text.replace(/\r\n?/g, '\n').split('\n').map(expandTabs)
  const raw = parseBlocks(lines, refs).blocks
  return raw.map((b) => finish(b, refs))
}

/** One paragraph's inline content (reference links resolve against `refs`). */
export function parseInline(text: string, refs: ReadonlyMap<string, LinkRef> = new Map()): Inline[] {
  return new InlineParser(text, refs).parse()
}

export interface LinkRef {
  href: string
  title: string | null
}

type Refs = Map<string, LinkRef>

// ── Blocks ───────────────────────────────────────────────────────────────────

type RawBlock =
  | { type: 'heading'; level: 1 | 2 | 3 | 4 | 5 | 6; raw: string }
  | { type: 'paragraph'; raw: string }
  | { type: 'code'; lang: string | null; text: string }
  | { type: 'quote'; children: RawBlock[] }
  | { type: 'list'; ordered: boolean; start: number; tight: boolean; items: RawItem[] }
  | { type: 'table'; align: Align[]; head: string[]; rows: string[][] }
  | { type: 'rule' }

interface RawItem {
  checked: boolean | null
  children: RawBlock[]
}

function finish(b: RawBlock, refs: Refs): Block {
  switch (b.type) {
    case 'heading':
      return { type: 'heading', level: b.level, children: parseInline(b.raw, refs) }
    case 'paragraph':
      return { type: 'paragraph', children: parseInline(b.raw, refs) }
    case 'quote':
      return { type: 'quote', children: b.children.map((c) => finish(c, refs)) }
    case 'list':
      return {
        type: 'list',
        ordered: b.ordered,
        start: b.start,
        tight: b.tight,
        items: b.items.map((it) => ({ checked: it.checked, children: it.children.map((c) => finish(c, refs)) })),
      }
    case 'table':
      return {
        type: 'table',
        align: b.align,
        head: b.head.map((c) => parseInline(c, refs)),
        rows: b.rows.map((r) => r.map((c) => parseInline(c, refs))),
      }
    default:
      return b
  }
}

/** Tabs in the leading whitespace as spaces (stops of 4), which is all the block rules look at. */
function expandTabs(line: string): string {
  if (!line.includes('\t')) return line
  let out = ''
  let i = 0
  for (; i < line.length; i++) {
    const c = line[i]
    if (c === ' ') out += ' '
    else if (c === '\t') out += ' '.repeat(4 - (out.length % 4))
    else if (c === '>' && /^ *(?:> *)*$/.test(out)) out += '>'
    else break
  }
  return out + line.slice(i)
}

const isBlank = (line: string) => /^[ \t]*$/.test(line)
const indentOf = (line: string) => /^ */.exec(line)?.[0].length ?? 0

const FENCE = /^( {0,3})(`{3,}|~{3,})(.*)$/
const ATX = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?[ \t]*$/
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/
const QUOTE = /^ {0,3}> ?/
const SETEXT = /^ {0,3}(=+|-+)[ \t]*$/
const DELIM_ROW = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/
const REF_DEF =
  /^ {0,3}\[((?:[^\]\\]|\\.){1,999})\]:[ \t]*(?:<([^<>\n]*)>|(\S+))(?:[ \t]+("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\((?:[^()\\]|\\.)*\)))?[ \t]*$/

interface Fence {
  indent: number
  char: string
  length: number
  info: string
}

function fenceOf(line: string): Fence | null {
  const m = FENCE.exec(line)
  if (!m) return null
  const info = m[3].trim()
  if (m[2][0] === '`' && info.includes('`')) return null
  return { indent: m[1].length, char: m[2][0], length: m[2].length, info }
}

interface Marker {
  ordered: boolean
  /** The bullet character, or the ordered delimiter (`.` or `)`). */
  kind: string
  start: number
  /** Where the item's content starts (columns). */
  width: number
  content: string
  empty: boolean
}

function markerOf(line: string): Marker | null {
  const m = /^( {0,3})([-+*]|(\d{1,9})([.)]))(.*)$/.exec(line)
  if (!m) return null
  const after = m[5]
  if (after !== '' && after[0] !== ' ') return null
  const end = m[1].length + m[2].length
  const spaces = indentOf(after)
  const empty = isBlank(after)
  let width: number
  let content: string
  if (empty) {
    width = end + 1
    content = ''
  } else if (spaces > 4) {
    width = end + 1
    content = after.slice(1)
  } else {
    width = end + spaces
    content = after.slice(spaces)
  }
  const ordered = m[3] !== undefined
  return {
    ordered,
    kind: ordered ? m[4] : m[2],
    start: ordered ? Number.parseInt(m[3], 10) : 1,
    width,
    content,
    empty,
  }
}

/** Whether `line` starts a block that ends a paragraph (and so is no lazy line). */
function interrupts(line: string): boolean {
  if (fenceOf(line) || ATX.test(line) || RULE.test(line) || QUOTE.test(line)) return true
  const m = markerOf(line)
  return !!m && !m.empty && (!m.ordered || m.start === 1)
}

/** Splits a table row into its cells (`\|` is a pipe inside a cell). */
function splitRow(line: string): string[] {
  let s = line.trim()
  if (s.startsWith('|')) s = s.slice(1)
  if (s.endsWith('|') && !s.endsWith('\\|')) s = s.slice(0, -1)
  const cells: string[] = []
  let cur = ''
  for (let i = 0; i < s.length; i++) {
    const c = s[i]
    if (c === '\\' && s[i + 1] === '|') {
      cur += '|'
      i++
    } else if (c === '|') {
      cells.push(cur.trim())
      cur = ''
    } else cur += c
  }
  cells.push(cur.trim())
  return cells
}

/** The alignments when `lines[i]` and `lines[i + 1]` open a table, else null. */
function tableAt(lines: string[], i: number): Align[] | null {
  const head = lines[i]
  const delim = lines[i + 1]
  if (delim === undefined || !head.includes('|') || !delim.includes('|') || !DELIM_ROW.test(delim)) return null
  if (indentOf(head) > 3) return null
  const cells = splitRow(delim)
  if (cells.length !== splitRow(head).length) return null
  return cells.map((c) => {
    const left = c.startsWith(':')
    const right = c.endsWith(':')
    return left && right ? 'center' : right ? 'right' : left ? 'left' : null
  })
}

/** Whether `lines` (a container's so far) end inside an open fenced code block or indented code. */
function inCode(lines: string[]): boolean {
  let open: Fence | null = null
  for (const line of lines) {
    if (open) {
      const close = fenceOf(line)
      if (close && close.char === open.char && close.length >= open.length && !close.info) open = null
    } else open = fenceOf(line)
  }
  if (open) return true
  const last = lines[lines.length - 1]
  return last !== undefined && indentOf(last) >= 4 && !isBlank(last)
}

function parseBlocks(lines: string[], refs: Refs): { blocks: RawBlock[]; blankBetween: boolean } {
  const blocks: RawBlock[] = []
  let blankBetween = false
  let blank = false
  let i = 0
  const n = lines.length
  while (i < n) {
    const line = lines[i]
    if (isBlank(line)) {
      blank = true
      i++
      continue
    }
    if (blank && blocks.length) blankBetween = true
    blank = false

    // Indented code.
    if (indentOf(line) >= 4) {
      const code: string[] = []
      while (i < n && (isBlank(lines[i]) || indentOf(lines[i]) >= 4)) {
        code.push(lines[i].slice(Math.min(4, indentOf(lines[i]))))
        i++
      }
      while (code.length && isBlank(code[code.length - 1])) {
        code.pop()
        i--
      }
      blocks.push({ type: 'code', lang: null, text: code.join('\n') })
      continue
    }

    // Fenced code.
    const fence = fenceOf(line)
    if (fence) {
      i++
      const code: string[] = []
      while (i < n) {
        const close = fenceOf(lines[i])
        if (close && close.char === fence.char && close.length >= fence.length && !close.info) {
          i++
          break
        }
        const l = lines[i]
        code.push(l.slice(Math.min(fence.indent, indentOf(l))))
        i++
      }
      const lang = fence.info ? unescapeText(fence.info.split(/\s+/)[0]) : null
      blocks.push({ type: 'code', lang: lang || null, text: code.join('\n') })
      continue
    }

    // ATX heading.
    const atx = ATX.exec(line)
    if (atx) {
      const raw = (atx[2] ?? '').replace(/(?:^|[ \t]+)#+[ \t]*$/, '').trim()
      blocks.push({ type: 'heading', level: atx[1].length as 1, raw })
      i++
      continue
    }

    // Thematic break.
    if (RULE.test(line)) {
      blocks.push({ type: 'rule' })
      i++
      continue
    }

    // Blockquote.
    if (QUOTE.test(line)) {
      const inner: string[] = []
      while (i < n) {
        const l = lines[i]
        const m = QUOTE.exec(l)
        if (m) {
          inner.push(l.slice(m[0].length))
          i++
          continue
        }
        const prev = inner[inner.length - 1]
        if (!isBlank(l) && prev !== undefined && !isBlank(prev) && !interrupts(l) && !inCode(inner)) {
          inner.push(l)
          i++
          continue
        }
        break
      }
      blocks.push({ type: 'quote', children: parseBlocks(inner, refs).blocks })
      continue
    }

    // List.
    const first = markerOf(line)
    if (first) {
      const list = parseList(lines, i, first, refs)
      blocks.push(list.block)
      i = list.end
      continue
    }

    // Table.
    const align = tableAt(lines, i)
    if (align) {
      const head = fit(splitRow(line), align.length)
      i += 2
      const rows: string[][] = []
      while (i < n && !isBlank(lines[i]) && !interrupts(lines[i])) {
        rows.push(fit(splitRow(lines[i]), align.length))
        i++
      }
      blocks.push({ type: 'table', align, head, rows })
      continue
    }

    // Paragraph (or a setext heading).
    const para: string[] = [line]
    i++
    let level: 1 | 2 | 0 = 0
    while (i < n) {
      const l = lines[i]
      if (isBlank(l)) break
      const setext = SETEXT.exec(l)
      if (setext) {
        level = setext[1][0] === '=' ? 1 : 2
        i++
        break
      }
      if (interrupts(l) || tableAt(lines, i)) break
      para.push(l)
      i++
    }
    const rest = takeRefs(para, refs)
    const raw = rest.map((l) => l.replace(/^[ \t]+/, '')).join('\n')
    if (level) {
      if (rest.length) blocks.push({ type: 'heading', level, raw: raw.trim() })
      else if (level === 2) blocks.push({ type: 'rule' })
    } else if (rest.length) blocks.push({ type: 'paragraph', raw: raw.replace(/[ \t]+$/, '') })
  }
  return { blocks, blankBetween }
}

function fit(cells: string[], count: number): string[] {
  if (cells.length > count) return cells.slice(0, count)
  while (cells.length < count) cells.push('')
  return cells
}

/** Takes the link reference definitions off the start of a paragraph's lines. */
function takeRefs(lines: string[], refs: Refs): string[] {
  let k = 0
  while (k < lines.length) {
    const m = REF_DEF.exec(lines[k])
    if (!m) break
    const label = normalizeLabel(m[1])
    if (!label) break
    if (!refs.has(label)) {
      const title = m[4] ? unescapeText(m[4].slice(1, -1)) : null
      refs.set(label, { href: unescapeText(m[2] ?? m[3] ?? ''), title })
    }
    k++
  }
  return k ? lines.slice(k) : lines
}

function normalizeLabel(label: string): string {
  return label.trim().replace(/\s+/g, ' ').toLowerCase().toUpperCase()
}

function sameList(a: Marker, b: Marker): boolean {
  return a.ordered === b.ordered && a.kind === b.kind
}

function parseList(lines: string[], from: number, first: Marker, refs: Refs): { block: RawBlock; end: number } {
  const items: RawItem[] = []
  let tight = true
  let i = from
  const n = lines.length
  let marker: Marker | null = first
  while (marker) {
    const body: string[] = [marker.content]
    i++
    while (i < n) {
      const l = lines[i]
      if (isBlank(l)) {
        // An item that starts empty takes at most one blank line.
        if (marker.empty && body.length === 1) break
        body.push('')
        i++
        continue
      }
      if (indentOf(l) >= marker.width) {
        body.push(l.slice(marker.width))
        i++
        continue
      }
      const prev = body[body.length - 1]
      if (!isBlank(prev) && !interrupts(l) && !inCode(body) && !markerOf(l) && !RULE.test(l)) {
        body.push(l)
        i++
        continue
      }
      break
    }
    let trailing = 0
    while (body.length > 1 && isBlank(body[body.length - 1])) {
      body.pop()
      trailing++
    }
    const parsed = parseBlocks(body, refs)
    if (parsed.blankBetween) tight = false
    let checked: boolean | null = null
    const head = parsed.blocks[0]
    if (head?.type === 'paragraph') {
      const task = /^\[([ xX])\](?:[ \t]+|$)/.exec(head.raw)
      if (task && head.raw.length > task[0].length) {
        checked = task[1] !== ' '
        head.raw = head.raw.slice(task[0].length)
      }
    }
    items.push({ checked, children: parsed.blocks })
    const next = i < n ? markerOf(lines[i]) : null
    if (next && sameList(first, next) && !RULE.test(lines[i])) {
      if (trailing) tight = false
      marker = next
    } else {
      i -= trailing
      marker = null
    }
  }
  return {
    block: { type: 'list', ordered: first.ordered, start: first.start, tight, items },
    end: i,
  }
}

// ── Inlines ──────────────────────────────────────────────────────────────────

/** A node of the inline parser's working tree (a linked list, so wrapping a run is cheap). */
interface Node {
  kind: 'root' | 'text' | 'code' | 'break' | 'softbreak' | 'em' | 'strong' | 'del' | 'link' | 'image'
  value: string
  href: string
  title: string | null
  /** A delimiter or bracket run: never merged with the text around it. */
  fixed: boolean
  first: Node | null
  last: Node | null
  prev: Node | null
  next: Node | null
  parent: Node | null
}

function node(kind: Node['kind'], value = '', fixed = false): Node {
  return { kind, value, href: '', title: null, fixed, first: null, last: null, prev: null, next: null, parent: null }
}

function append(parent: Node, child: Node): void {
  child.parent = parent
  child.prev = parent.last
  child.next = null
  if (parent.last) parent.last.next = child
  else parent.first = child
  parent.last = child
}

function unlink(n: Node): void {
  if (n.prev) n.prev.next = n.next
  else if (n.parent) n.parent.first = n.next
  if (n.next) n.next.prev = n.prev
  else if (n.parent) n.parent.last = n.prev
  n.prev = n.next = n.parent = null
}

function insertAfter(ref: Node, n: Node): void {
  const parent = ref.parent as Node
  n.parent = parent
  n.prev = ref
  n.next = ref.next
  if (ref.next) ref.next.prev = n
  else parent.last = n
  ref.next = n
}

/** Moves the nodes after `from` up to (not including) `to` (null: the end) into `into`. */
function moveBetween(from: Node, to: Node | null, into: Node): void {
  let cur = from.next
  while (cur && cur !== to) {
    const next: Node | null = cur.next
    unlink(cur)
    append(into, cur)
    cur = next
  }
}

interface Delim {
  node: Node
  char: string
  count: number
  orig: number
  canOpen: boolean
  canClose: boolean
  prev: Delim | null
  next: Delim | null
}

interface Bracket {
  node: Node
  image: boolean
  active: boolean
  /** The delimiter stack's top when the bracket opened. */
  bottom: Delim | null
  /** Where the bracket's text starts in the source. */
  index: number
  prev: Bracket | null
}

const ESCAPABLE = /[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]/
const PUNCT = /[\p{P}\p{S}]/u
const SPACE = /\s/u

const ENTITIES: Record<string, string> = {
  amp: '&',
  lt: '<',
  gt: '>',
  quot: '"',
  apos: "'",
  nbsp: ' ',
  copy: '©',
  reg: '®',
  trade: '™',
  hellip: '…',
  mdash: '—',
  ndash: '–',
  lsquo: '‘',
  rsquo: '’',
  ldquo: '“',
  rdquo: '”',
  laquo: '«',
  raquo: '»',
  middot: '·',
  bull: '•',
  deg: '°',
  times: '×',
  divide: '÷',
  plusmn: '±',
  larr: '←',
  rarr: '→',
  uarr: '↑',
  darr: '↓',
  harr: '↔',
  euro: '€',
  pound: '£',
  yen: '¥',
  cent: '¢',
  sect: '§',
  para: '¶',
}

const ENTITY = /&(?:#[xX]([0-9a-fA-F]{1,6})|#([0-9]{1,7})|([A-Za-z][A-Za-z0-9]{1,31}));/y

function codePoint(cp: number): string {
  return cp === 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) ? '�' : String.fromCodePoint(cp)
}

/** An entity at `pos`: its text and length, or null. */
function entityAt(src: string, pos: number): { text: string; length: number } | null {
  ENTITY.lastIndex = pos
  const m = ENTITY.exec(src)
  if (!m) return null
  if (m[1] !== undefined) return { text: codePoint(Number.parseInt(m[1], 16)), length: m[0].length }
  if (m[2] !== undefined) return { text: codePoint(Number.parseInt(m[2], 10)), length: m[0].length }
  const named = ENTITIES[m[3]]
  return named === undefined ? null : { text: named, length: m[0].length }
}

/** Backslash escapes and entities resolved (a link's destination, title, a code block's language). */
function unescapeText(s: string): string {
  if (!s.includes('\\') && !s.includes('&')) return s
  let out = ''
  for (let i = 0; i < s.length; i++) {
    const c = s[i]
    if (c === '\\' && i + 1 < s.length && ESCAPABLE.test(s[i + 1])) {
      out += s[++i]
    } else if (c === '&') {
      const e = entityAt(s, i)
      if (e) {
        out += e.text
        i += e.length - 1
      } else out += c
    } else out += c
  }
  return out
}

const AUTOLINK = /<([A-Za-z][A-Za-z0-9.+-]{1,31}:[^<>\p{Cc} ]*)>/uy
const EMAIL =
  /<([a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*)>/y
const BARE_URL = /(?:https?:\/\/|www\.)[^\s<]*/y
const BARE_DOMAIN = /^(?:https?:\/\/|www\.)[\p{L}\p{N}_-]+/u

class InlineParser {
  private readonly src: string
  private readonly refs: ReadonlyMap<string, LinkRef>
  private pos = 0
  private readonly root = node('root')
  private top: Delim | null = null
  private brackets: Bracket | null = null

  constructor(src: string, refs: ReadonlyMap<string, LinkRef>) {
    this.src = src
    this.refs = refs
  }

  parse(): Inline[] {
    const src = this.src
    while (this.pos < src.length) {
      const c = src[this.pos]
      switch (c) {
        case '\\':
          this.backslash()
          break
        case '`':
          this.backticks()
          break
        case '*':
        case '_':
        case '~':
          this.delimiters(c)
          break
        case '[':
          this.openBracket(false, 1)
          break
        case '!':
          if (src[this.pos + 1] === '[') this.openBracket(true, 2)
          else this.text(c, 1)
          break
        case ']':
          this.closeBracket()
          break
        case '<':
          if (!this.autolink()) this.text(c, 1)
          break
        case '&': {
          const e = entityAt(src, this.pos)
          if (e) this.text(e.text, e.length)
          else this.text(c, 1)
          break
        }
        case '\n':
          this.newline(false)
          break
        case 'h':
        case 'w':
          if (!this.bareUrl()) this.text(c, 1)
          break
        default: {
          // A run of ordinary characters at once.
          let end = this.pos + 1
          while (end < src.length && !/[\\`*_~[\]!<&\nhw]/.test(src[end])) end++
          this.text(src.slice(this.pos, end), end - this.pos)
        }
      }
    }
    this.processEmphasis(null)
    return convert(this.root, false)
  }

  /** Adds plain text and moves past `consumed` source characters. */
  private text(s: string, consumed: number): void {
    this.pos += consumed
    const last = this.root.last
    if (last && last.kind === 'text' && !last.fixed) last.value += s
    else append(this.root, node('text', s))
  }

  private backslash(): void {
    const next = this.src[this.pos + 1]
    if (next === '\n') {
      this.pos++
      this.newline(true)
    } else if (next !== undefined && ESCAPABLE.test(next)) this.text(next, 2)
    else this.text('\\', 1)
  }

  private newline(hard: boolean): void {
    const last = this.root.last
    let isHard = hard
    if (last && last.kind === 'text' && !last.fixed) {
      if (/ {2,}$/.test(last.value)) isHard = true
      last.value = last.value.replace(/ +$/, '')
    }
    append(this.root, node(isHard ? 'break' : 'softbreak'))
    this.pos++
    while (this.src[this.pos] === ' ') this.pos++
  }

  private backticks(): void {
    const src = this.src
    let k = 0
    while (src[this.pos + k] === '`') k++
    let search = this.pos + k
    while (search < src.length) {
      const at = src.indexOf('`', search)
      if (at < 0) break
      let run = 0
      while (src[at + run] === '`') run++
      if (run === k) {
        let content = src.slice(this.pos + k, at).replace(/\n/g, ' ')
        if (content.length > 2 && content[0] === ' ' && content[content.length - 1] === ' ' && content.trim()) {
          content = content.slice(1, -1)
        }
        append(this.root, node('code', content))
        this.pos = at + k
        return
      }
      search = at + run
    }
    this.text('`'.repeat(k), k)
  }

  private delimiters(c: string): void {
    const src = this.src
    let k = 0
    while (src[this.pos + k] === c) k++
    const before = this.pos > 0 ? src[this.pos - 1] : '\n'
    const after = this.pos + k < src.length ? src[this.pos + k] : '\n'
    const afterSpace = SPACE.test(after)
    const beforeSpace = SPACE.test(before)
    const afterPunct = PUNCT.test(after)
    const beforePunct = PUNCT.test(before)
    const left = !afterSpace && (!afterPunct || beforeSpace || beforePunct)
    const right = !beforeSpace && (!beforePunct || afterSpace || afterPunct)
    let canOpen: boolean
    let canClose: boolean
    if (c === '_') {
      canOpen = left && (!right || beforePunct)
      canClose = right && (!left || afterPunct)
    } else {
      canOpen = left
      canClose = right
    }
    if (c === '~' && k > 2) {
      canOpen = false
      canClose = false
    }
    const n = node('text', c.repeat(k), true)
    append(this.root, n)
    this.pos += k
    if (canOpen || canClose) {
      const d: Delim = { node: n, char: c, count: k, orig: k, canOpen, canClose, prev: this.top, next: null }
      if (this.top) this.top.next = d
      this.top = d
    }
  }

  private openBracket(image: boolean, length: number): void {
    const n = node('text', image ? '![' : '[', true)
    append(this.root, n)
    this.pos += length
    this.brackets = { node: n, image, active: true, bottom: this.top, index: this.pos, prev: this.brackets }
  }

  private closeBracket(): void {
    const opener = this.brackets
    if (!opener) {
      this.text(']', 1)
      return
    }
    if (!opener.active) {
      this.brackets = opener.prev
      this.text(']', 1)
      return
    }
    const label = this.src.slice(opener.index, this.pos)
    const target = this.linkTarget(this.pos + 1, label)
    if (!target) {
      this.brackets = opener.prev
      this.text(']', 1)
      return
    }
    this.processEmphasis(opener.bottom)
    const link = node(opener.image ? 'image' : 'link')
    link.href = target.href
    link.title = target.title
    moveBetween(opener.node, null, link)
    insertAfter(opener.node, link)
    unlink(opener.node)
    this.brackets = opener.prev
    if (!opener.image) {
      // No links inside links: the earlier openers turn to text.
      for (let b = this.brackets; b; b = b.prev) if (!b.image) b.active = false
    }
    this.pos = target.end
  }

  /** The link after `]` at `at`: an inline `(dest "title")`, `[ref]`, `[]` or a shortcut. */
  private linkTarget(at: number, label: string): { href: string; title: string | null; end: number } | null {
    const src = this.src
    if (src[at] === '(') {
      const inline = this.inlineTarget(at + 1)
      if (inline) return inline
    }
    if (src[at] === '[') {
      const close = findLabelEnd(src, at + 1)
      if (close >= 0) {
        const ref = src.slice(at + 1, close)
        const key = normalizeLabel(ref || label)
        const found = key ? this.refs.get(key) : undefined
        if (found) return { href: found.href, title: found.title, end: close + 1 }
        if (ref) return null
      }
    }
    const key = normalizeLabel(label)
    const found = key && label.length <= 999 ? this.refs.get(key) : undefined
    return found ? { href: found.href, title: found.title, end: at } : null
  }

  private inlineTarget(from: number): { href: string; title: string | null; end: number } | null {
    const src = this.src
    let i = skipSpace(src, from)
    let href = ''
    if (src[i] === '<') {
      const close = src.slice(i + 1).search(/[<>\n]/)
      if (close < 0 || src[i + 1 + close] !== '>') return null
      href = src.slice(i + 1, i + 1 + close)
      i = i + 2 + close
    } else {
      let depth = 0
      const start = i
      while (i < src.length) {
        const c = src[i]
        if (c === '\\' && i + 1 < src.length && ESCAPABLE.test(src[i + 1])) {
          i += 2
          continue
        }
        if (c === '(') depth++
        else if (c === ')') {
          if (depth === 0) break
          depth--
        } else if (/[\s\p{Cc}]/u.test(c)) break
        i++
      }
      if (depth !== 0) return null
      href = src.slice(start, i)
    }
    const beforeTitle = i
    i = skipSpace(src, i)
    let title: string | null = null
    const q = src[i]
    if (i > beforeTitle && (q === '"' || q === "'" || q === '(')) {
      const end = q === '(' ? ')' : q
      let j = i + 1
      while (j < src.length && src[j] !== end) {
        if (src[j] === '\\') j++
        j++
      }
      if (j >= src.length) return null
      title = unescapeText(src.slice(i + 1, j))
      i = skipSpace(src, j + 1)
    }
    if (src[i] !== ')') return null
    return { href: unescapeText(href), title, end: i + 1 }
  }

  private autolink(): boolean {
    AUTOLINK.lastIndex = this.pos
    const m = AUTOLINK.exec(this.src)
    if (m) {
      this.link(m[1], m[1])
      this.pos += m[0].length
      return true
    }
    EMAIL.lastIndex = this.pos
    const e = EMAIL.exec(this.src)
    if (e) {
      this.link(`mailto:${e[1]}`, e[1])
      this.pos += e[0].length
      return true
    }
    return false
  }

  /** GFM's extended autolink: `https://…`, `http://…` and `www.…` at the start of a word. */
  private bareUrl(): boolean {
    const src = this.src
    const before = this.pos > 0 ? src[this.pos - 1] : ' '
    if (!/[\s*_~(]/.test(before)) return false
    BARE_URL.lastIndex = this.pos
    const m = BARE_URL.exec(src)
    if (!m || !BARE_DOMAIN.test(m[0])) return false
    let url = m[0]
    for (;;) {
      const last = url[url.length - 1]
      if (/[?!.,:*_~'"]/.test(last)) url = url.slice(0, -1)
      else if (last === ')') {
        const open = url.split('(').length - 1
        const close = url.split(')').length - 1
        if (close > open) url = url.slice(0, -1)
        else break
      } else if (last === ';') {
        const entity = /&[A-Za-z0-9]+;$/.exec(url)
        if (entity) url = url.slice(0, -entity[0].length)
        else break
      } else break
    }
    if (!BARE_DOMAIN.test(url) || /^(?:https?:\/\/|www\.)$/.test(url)) return false
    this.link(url.startsWith('www.') ? `http://${url}` : url, url)
    this.pos += url.length
    return true
  }

  private link(href: string, label: string): void {
    const l = node('link')
    l.href = href
    append(l, node('text', label))
    append(this.root, l)
  }

  private removeDelim(d: Delim): void {
    if (d.prev) d.prev.next = d.next
    if (d.next) d.next.prev = d.prev
    else this.top = d.prev
  }

  /** CommonMark's "process emphasis" over the delimiters above `bottom`. */
  private processEmphasis(bottom: Delim | null): void {
    const openersBottom = new Map<string, Delim | null>()
    let closer: Delim | null = this.top
    if (closer === bottom) closer = null
    while (closer && closer.prev !== bottom) closer = closer.prev
    while (closer) {
      if (!closer.canClose) {
        closer = closer.next
        continue
      }
      const key = `${closer.char}${closer.canOpen ? 1 : 0}${closer.orig % 3}${closer.char === '~' ? closer.count : ''}`
      const floor = openersBottom.has(key) ? (openersBottom.get(key) ?? null) : bottom
      let opener = closer.prev
      let found = false
      while (opener && opener !== bottom && opener !== floor) {
        if (opener.char === closer.char && opener.canOpen) {
          if (closer.char === '~') found = opener.count === closer.count
          else {
            const odd =
              (closer.canOpen || opener.canClose) &&
              (opener.orig + closer.orig) % 3 === 0 &&
              !(opener.orig % 3 === 0 && closer.orig % 3 === 0)
            found = !odd
          }
          if (found) break
        }
        opener = opener.prev
      }
      if (!found || !opener) {
        openersBottom.set(key, closer.prev)
        const next: Delim | null = closer.next
        if (!closer.canOpen) this.removeDelim(closer)
        closer = next
        continue
      }
      const use = closer.char === '~' ? closer.count : closer.count >= 2 && opener.count >= 2 ? 2 : 1
      opener.count -= use
      closer.count -= use
      opener.node.value = opener.node.value.slice(0, opener.count)
      closer.node.value = closer.node.value.slice(0, closer.count)
      const wrap = node(closer.char === '~' ? 'del' : use === 2 ? 'strong' : 'em')
      moveBetween(opener.node, closer.node, wrap)
      insertAfter(opener.node, wrap)
      // The delimiters in between are now text.
      let d = closer.prev
      while (d && d !== opener) {
        const prev: Delim | null = d.prev
        this.removeDelim(d)
        d = prev
      }
      if (opener.count === 0) {
        unlink(opener.node)
        this.removeDelim(opener)
      }
      if (closer.count === 0) {
        const next: Delim | null = closer.next
        unlink(closer.node)
        this.removeDelim(closer)
        closer = next
      }
    }
    while (this.top && this.top !== bottom) this.removeDelim(this.top)
  }
}

function skipSpace(src: string, i: number): number {
  let j = i
  let newlines = 0
  while (j < src.length && /[ \t\n]/.test(src[j])) {
    if (src[j] === '\n' && ++newlines > 1) break
    j++
  }
  return j
}

/** The index of the `]` closing a link label that starts at `from`, or -1. */
function findLabelEnd(src: string, from: number): number {
  for (let i = from; i < src.length && i - from <= 999; i++) {
    const c = src[i]
    if (c === '\\') i++
    else if (c === '[') return -1
    else if (c === ']') return i
  }
  return -1
}

/** The working tree's children as the public tree (text merged, empty text dropped, no link in a link). */
function convert(parent: Node, inLink: boolean): Inline[] {
  const out: Inline[] = []
  const push = (inl: Inline) => {
    const last = out[out.length - 1]
    if (inl.type === 'text') {
      if (!inl.text) return
      if (last?.type === 'text') {
        last.text += inl.text
        return
      }
    }
    out.push(inl)
  }
  for (let n = parent.first; n; n = n.next) {
    switch (n.kind) {
      case 'text':
        push({ type: 'text', text: n.value })
        break
      case 'code':
        push({ type: 'code', text: n.value })
        break
      case 'break':
        push({ type: 'break' })
        break
      case 'softbreak':
        push({ type: 'softbreak' })
        break
      case 'em':
      case 'strong':
      case 'del':
        push({ type: n.kind, children: convert(n, inLink) })
        break
      case 'link':
        if (inLink) for (const c of convert(n, true)) push(c)
        else push({ type: 'link', href: n.href, title: n.title, children: convert(n, true) })
        break
      case 'image':
        push({ type: 'image', href: n.href, title: n.title, alt: plainText(convert(n, inLink)) })
        break
      default:
        break
    }
  }
  return out
}

/** The text of inlines, without their marks (an image's alt, a heading's anchor). */
export function plainText(inlines: Inline[]): string {
  let s = ''
  for (const inl of inlines) {
    switch (inl.type) {
      case 'text':
      case 'code':
        s += inl.text
        break
      case 'break':
      case 'softbreak':
        s += ' '
        break
      case 'image':
        s += inl.alt
        break
      default:
        s += plainText(inl.children)
    }
  }
  return s
}
