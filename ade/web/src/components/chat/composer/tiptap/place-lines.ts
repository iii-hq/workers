import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import { Selection, TextSelection, type Transaction } from '@tiptap/pm/state'

/** A chip or a mention counts as one letter. */
export const words = (doc: ProseMirrorNode, from: number, to: number) =>
  doc.textBetween(from, to, '\n', '\uFFFC')

/** Without what Markdown writes styles with: that is shown and hidden. */
export const letters = (doc: ProseMirrorNode, from: number, to: number) =>
  words(doc, from, to).replace(/[*_~`]/g, '')

/** The lines of a draft, and where the letters of each begin. */
function linesOf(doc: ProseMirrorNode) {
  const lines: Array<{ node: ProseMirrorNode; start: number }> = []
  doc.descendants((node, at) => {
    if (node.isTextblock) lines.push({ node, start: at + 1 })
    return !node.isTextblock
  })
  return lines
}

const withoutSpaces = (text: string) => text.replace(/\s/g, '')

/**
 * Nesting an item builds the whole draft again, and so does its undo: no
 * position in it survives. The lines and their letters are the same ones, but
 * for a space beside a file, so a place is found by them. Null for any other
 * change.
 */
export function sameLines({
  before,
  doc,
  docs,
  mapping,
}: Transaction): ((pos: number) => number) | null {
  let rebuilt = false
  mapping.maps.forEach((map, step) => {
    map.forEach((from, to) => {
      rebuilt ||= from === 0 && to === docs[step].content.size
    })
  })
  if (!rebuilt) return null
  const upTo = (node: ProseMirrorNode, end: number) => letters(node, 0, end)
  const [old, now] = [linesOf(before), linesOf(doc)]
  const same =
    old.length === now.length &&
    old.every(
      ({ node }, i) =>
        withoutSpaces(upTo(node, node.content.size)) ===
        withoutSpaces(upTo(now[i].node, now[i].node.content.size)),
    )
  if (!same) return null
  return (pos) => {
    const at = inlineAt(before, pos)
    const line = old.findIndex(
      ({ node, start }) => at >= start && at <= start + node.content.size,
    )
    if (line < 0) return TextSelection.atEnd(doc).from
    const said = upTo(old[line].node, at - old[line].start)
    const count = withoutSpaces(said).length
    const { node, start } = now[line]
    let [low, high] = [0, node.content.size]
    while (low < high) {
      const middle = (low + high) >> 1
      if (withoutSpaces(upTo(node, middle)).length < count) low = middle + 1
      else high = middle
    }
    // Behind a space, or at the start of the line: right before the next letter.
    if (said === '' || /\s$/.test(said)) {
      while (
        /^\s$/.test(
          node.textBetween(
            low,
            Math.min(low + 1, node.content.size),
            '\n',
            '\uFFFC',
          ),
        )
      )
        low += 1
    }
    return start + low
  }
}

/** `pos`, or the nearest place in a line: a place can end up between two. */
export function inlineAt(doc: ProseMirrorNode, pos: number): number {
  const $pos = doc.resolve(Math.min(pos, doc.content.size))
  return $pos.parent.inlineContent ? $pos.pos : Selection.near($pos, -1).from
}
