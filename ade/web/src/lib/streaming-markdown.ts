import { cloneElement, isValidElement, type ReactNode } from 'react'

/** A top-level block of a parsed text, as offsets into that text. */
export interface BlockRange {
  start: number
  end: number
}

export interface ParsedMarkdown {
  /** The document's top-level nodes, keyed `<tag>-<n>` by react-markdown. */
  nodes: ReactNode[]
  blocks: BlockRange[]
  /**
   * A link or footnote definition. It reaches back into text above it, so
   * the document can only be read as a whole.
   */
  hasDefinition: boolean
  /** From here on nothing is finished: a formula may still be open. */
  heldFrom?: number
}

type ParseMarkdown = (source: string) => ParsedMarkdown

/**
 * Where the open end of `source` starts: everything above it is finished,
 * whatever arrives next. 0 when nothing is.
 *
 * A block is finished once a blank line and a later block follow it. That
 * later block has to start on a complete line: `* * *` is a rule until the
 * next character makes it an item of the list above.
 */
function openEnd(
  source: string,
  { blocks, heldFrom = Number.POSITIVE_INFINITY }: ParsedMarkdown,
): number {
  const lastBreak = source.lastIndexOf('\n')
  for (let i = blocks.length - 1; i > 0; i--) {
    const { start } = blocks[i]
    if (start > lastBreak || start > heldFrom) continue
    if (/\n[ \t]*\r?\n/.test(source.slice(blocks[i - 1].end, start))) {
      // From the line's start: a block's offset leaves out its indentation.
      return source.lastIndexOf('\n', start - 1) + 1
    }
  }
  return 0
}

/**
 * Reads a reply while it is being written. The text grows many times a
 * second, so finished blocks keep the elements they already have and only
 * the open end is parsed again. React then skips them too.
 *
 * Nodes carry the keys a parse of the whole text gives them, so nothing
 * remounts when the finished reply is parsed in one piece.
 */
export function createStreamingMarkdown(parse: ParseMarkdown) {
  let last = ''
  let finishedText = ''
  let finished: ReactNode[] = []
  let counts = new Map<string, number>()
  let whole = false

  const reset = () => {
    finishedText = ''
    finished = []
    counts = new Map()
    whole = false
  }

  /** Read all of it, for as long as a definition is in it. */
  const readWhole = (source: string) => {
    const { nodes, hasDefinition } = parse(source)
    whole = hasDefinition
    return nodes
  }

  /** Number `nodes` on from the finished ones, in `seen`. */
  const numbered = (nodes: ReactNode[], seen: Map<string, number>) =>
    nodes.map((node) => {
      if (!isValidElement(node) || node.key === null) return node
      const tag = node.key.slice(0, node.key.lastIndexOf('-'))
      const count = seen.get(tag) ?? 0
      seen.set(tag, count + 1)
      const key = `${tag}-${count}`
      return key === node.key ? node : cloneElement(node, { key })
    })

  return (source: string): ReactNode[] => {
    // What is finished was decided by the text after it, so that has to be
    // the same too.
    if (!source.startsWith(last)) reset()
    last = source
    if (whole) return readWhole(source)

    const open = source.slice(finishedText.length)
    let tail = parse(open)
    if (tail.hasDefinition) {
      reset()
      return readWhole(source)
    }

    const cut = openEnd(open, tail)
    if (cut > 0) {
      const done = numbered(parse(open.slice(0, cut)).nodes, counts)
      finished = [...finished, ...(finished.length ? ['\n'] : []), ...done]
      finishedText += open.slice(0, cut)
      tail = parse(open.slice(cut))
    }
    if (tail.nodes.length === 0) return finished
    const rest = numbered(tail.nodes, new Map(counts))
    return finished.length ? [...finished, '\n', ...rest] : rest
  }
}
