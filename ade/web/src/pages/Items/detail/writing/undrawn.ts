import { lookAtMarkdown, type MarkdownNode } from '@/lib/markdown'
import { remotePictureHost } from '@/lib/remote-picture'

/** Behind the language of a piece of code, up to the end of its first line. */
const FENCE = /^(?:`{3,}|~{3,})[ \t]*\S+(?=([^\r\n]*))/

/**
 * A picture's title with the space before it, up to the end of the picture. It
 * begins where the space does: from every one in a long run it takes seconds.
 */
const PICTURE_TITLE =
  /(?<!\s)\s+(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^()\\])*\))(?=\s*\)$)/s

/**
 * Where a text says something that is drawn nowhere, in its order: addresses
 * for its links, `[x]: address "title"`; a footnote nothing refers to; what
 * stands behind the language of a piece of code; a table's cells beyond its
 * columns; and the title of a picture that is held. It can say anything.
 */
export function undrawnIn(source: string): [start: number, end: number][] {
  const found: [number, number][] = []
  const look = (root: MarkdownNode) => {
    // Of two footnotes with one name the first is drawn.
    const notes = new Map<string, MarkdownNode>()
    // A table has the columns its first row has.
    const beyond = new Set<MarkdownNode>()
    const collect = (node: MarkdownNode) => {
      const { type, identifier = '', children } = node
      if (type === 'table')
        for (const row of children ?? [])
          for (const cell of row.children?.slice(
            children?.[0].children?.length,
          ) ?? [])
            beyond.add(cell)
      if (type === 'footnoteDefinition' && !notes.has(identifier))
        notes.set(identifier, node)
      children?.forEach(collect)
    }
    // One that only another undrawn one refers to isn't drawn either.
    const drawn = new Set<MarkdownNode>()
    const follow = (node: MarkdownNode) => {
      if (beyond.has(node)) return
      const { type, identifier = '', children } = node
      const note = type === 'footnoteReference' && notes.get(identifier)
      if (note && !drawn.has(note)) {
        drawn.add(note)
        note.children?.forEach(follow)
      }
      if (type !== 'footnoteDefinition') children?.forEach(follow)
    }
    const take = (node: MarkdownNode): void => {
      const { type, meta, url, title, position, children } = node
      const start = position?.start.offset
      const end = position?.end.offset
      if (start !== undefined && end !== undefined) {
        const isUndrawn =
          type === 'definition' ||
          beyond.has(node) ||
          (type === 'footnoteDefinition' && !drawn.has(node))
        if (isUndrawn) {
          found.push([start, end])
          return
        }
        const fence = type === 'code' && meta && FENCE.exec(source.slice(start))
        if (fence) {
          const from = start + fence[0].length
          found.push([from, from + fence[1].length])
        }
        const named =
          type === 'image' &&
          title &&
          url &&
          remotePictureHost(url) !== null &&
          PICTURE_TITLE.exec(source.slice(start, end))
        if (named) {
          const from = start + named.index
          found.push([from, from + named[0].length])
        }
      }
      children?.forEach(take)
    }
    collect(root)
    follow(root)
    take(root)
  }
  lookAtMarkdown(source, look)
  return found
}
