import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import type { TextRange } from '@/lib/phrase-words'

/** The draft's words, line by line, with their places in the document. */

/** Stands for a chip or token: no letter, and nothing to look for. */
export const ATOM = '\uFFFC'

export interface Line {
  node: ProseMirrorNode
  /** Where its content begins in the document. */
  pos: number
  /** Where it begins in the draft's text. */
  start: number
  text: string
  /** Code, or a quoted line. */
  silent: boolean
}

export function linesOf(doc: ProseMirrorNode): { lines: Line[]; text: string } {
  const lines: Line[] = []
  let start = 0
  const walk = (parent: ProseMirrorNode, at: number, silent: boolean) => {
    parent.forEach((node, offset) => {
      const pos = at + offset + 1
      const quiet =
        silent ||
        node.type.name === 'blockquote' ||
        Boolean(node.type.spec.code)
      if (!node.isTextblock) {
        walk(node, pos, quiet)
        return
      }
      const text = node.textBetween(0, node.content.size, undefined, (leaf) =>
        leaf.type.name === 'hardBreak' ? '\n' : ATOM,
      )
      lines.push({ node, pos, start, text, silent: quiet })
      start += text.length + 1
    })
  }
  walk(doc, 0, false)
  return { lines, text: lines.map((line) => line.text).join('\n') }
}

/** The inline code of a line, by place in it. */
export function codeIn({ node }: Line): TextRange[] {
  const ranges: TextRange[] = []
  node.forEach((child, start) => {
    if (child.marks.some((mark) => mark.type.spec.code)) {
      ranges.push({ start, end: start + child.nodeSize })
    }
  })
  return ranges
}
