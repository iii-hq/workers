/**
 * What "find in this chat" searches: a message's text the way it is read. A
 * phrase is found across bold words and links, not across paragraphs, cells
 * or lines of code.
 *
 * The same text is read from two places: from the parsed Markdown, for a
 * message that isn't drawn, and from the page, to mark the hits. Both go
 * through `RunReader`, so the third hit in one is the third in the other.
 */
import type { Root, RootContent } from 'hast'

/** What a message shows beside its own words: a block's header, a pill, a
 *  picture's name, a diagram. */
const SKIPPED =
  'img, [data-find-skip], [data-image-chip], [data-mermaid-diagram]'

/** A stretch of text a phrase can be found in; `N` is where it comes from. */
export interface TextRun<N = never> {
  text: string
  parts: { node: N; start: number; offsets: number[] }[]
}

const BLOCKS = new Set(
  'address article aside blockquote br caption dd details div dl dt figcaption figure footer h1 h2 h3 h4 h5 h6 header hr li main ol p pre section summary table tbody td tfoot th thead tr ul'.split(
    ' ',
  ),
)

/** Joins text nodes into runs, with white space as the page shows it. */
class RunReader<N> {
  readonly runs: TextRun<N>[] = []
  private run: TextRun<N> = { text: '', parts: [] }

  end() {
    if (this.run.text.trim()) this.runs.push(this.run)
    this.run = { text: '', parts: [] }
  }

  add(node: N, value: string, code: boolean) {
    let offsets: number[] = []
    let start = this.run.text.length
    const keep = () => {
      if (offsets.length > 0) this.run.parts.push({ node, start, offsets })
    }
    for (let at = 0; at < value.length; at += 1) {
      const char = value[at]
      if (code && (char === '\n' || char === '\r')) {
        keep()
        this.end()
        offsets = []
        start = 0
        continue
      }
      const space = /\s/.test(char)
      if (space && (this.run.text === '' || this.run.text.endsWith(' '))) {
        continue
      }
      this.run.text += space ? ' ' : char
      offsets.push(at)
    }
    keep()
  }
}

/** The runs of a parsed message. */
export function treeRuns(root: Root): string[] {
  const reader = new RunReader<null>()
  const visit = (node: Root | RootContent, code: boolean) => {
    // HTML in a reply is shown as it was written.
    if (node.type === 'text' || node.type === 'raw') {
      reader.add(null, node.value, code)
      return
    }
    if (node.type !== 'root' && node.type !== 'element') return
    const tag = node.type === 'element' ? node.tagName : ''
    const classes = String(
      (node.type === 'element' && node.properties?.className) || '',
    )
    // Not its own words, as SKIPPED on the page.
    if (tag === 'img' || /-mention\b|\blanguage-mermaid\b/i.test(classes)) {
      reader.end()
      return
    }
    const block = BLOCKS.has(tag)
    if (block) reader.end()
    for (const child of node.children) visit(child, code || tag === 'pre')
    if (block) reader.end()
  }
  visit(root, false)
  reader.end()
  return reader.runs.map((run) => run.text)
}

/** The runs of what is drawn in `root`, with their text nodes. */
export function domRuns(root: Element): TextRun<Text>[] {
  const reader = new RunReader<Text>()
  const visit = (node: Node, code: boolean) => {
    if (node.nodeType === Node.TEXT_NODE) {
      reader.add(node as Text, (node as Text).data, code)
      return
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return
    const element = node as Element
    const tag = element.tagName.toLowerCase()
    // A link's arrow: nothing to read, and the word goes on behind it.
    if (tag === 'svg') return
    if (element.matches(SKIPPED)) {
      reader.end()
      return
    }
    const block = BLOCKS.has(tag)
    if (block) reader.end()
    for (let child = node.firstChild; child; child = child.nextSibling) {
      visit(child, code || tag === 'pre')
    }
    if (block) reader.end()
  }
  visit(root, false)
  reader.end()
  return reader.runs
}

/** `text` without upper case, as long as it was: places have to stay. Greek
 *  has a small sigma of its own for the end of a word; a word being typed
 *  doesn't end yet. */
export function folded(text: string): string {
  let lower = text.toLowerCase()
  if (lower.length !== text.length) {
    lower = ''
    for (const char of text) {
      const low = char.toLowerCase()
      lower += low.length === char.length ? low : char
    }
  }
  return lower.replaceAll('ς', 'σ')
}

/** What is typed, as it is looked for. */
export function findNeedle(query: string): string {
  return folded(query.trim().replace(/\s+/g, ' '))
}

/** Where `needle` (from `findNeedle`) stands in `text`. */
export function occurrences(text: string, needle: string): number[] {
  if (!needle) return []
  const found: number[] = []
  const lower = folded(text)
  for (
    let at = lower.indexOf(needle);
    at >= 0;
    at = lower.indexOf(needle, at + needle.length)
  ) {
    found.push(at)
  }
  return found
}

/** How often `needle` stands in runs that are `folded` already. */
export function countIn(runs: readonly string[], needle: string): number {
  if (!needle) return 0
  return runs.reduce((sum, run) => sum + run.split(needle).length - 1, 0)
}

/** The places of `needle` in what is drawn in `root`, in reading order. */
export function findRanges(root: Element, needle: string): Range[] {
  const ranges: Range[] = []
  for (const run of domRuns(root)) {
    const place = (at: number) => {
      const part = run.parts.find(
        ({ start, offsets }) => at < start + offsets.length,
      )
      return part && { node: part.node, offset: part.offsets[at - part.start] }
    }
    for (const at of occurrences(run.text, needle)) {
      const from = place(at)
      const to = place(at + needle.length - 1)
      if (!from || !to) continue
      const range = root.ownerDocument.createRange()
      range.setStart(from.node, from.offset)
      range.setEnd(to.node, to.offset + 1)
      ranges.push(range)
    }
  }
  return ranges
}
