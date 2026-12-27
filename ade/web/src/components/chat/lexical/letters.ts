import { $isCodeNode } from '@lexical/code-core'
import {
  $createRangeSelection,
  $createRangeSelectionFromDom,
  $getRoot,
  $getSelection,
  $isElementNode,
  $isLineBreakNode,
  $isRangeSelection,
  $isTextNode,
  $setSelection,
  type ElementNode,
  type LexicalEditor,
  type LexicalNode,
  type PointType,
} from 'lexical'
import { $isAttachmentNode } from './AttachmentNode'
import { CHIP_MARK } from './composer-markdown'

export const lastOf = <T>(list: readonly T[], fits: (each: T) => boolean) =>
  [...list].reverse().find(fits)

interface Leaf {
  node: LexicalNode
  start: number
  length: number
}

/**
 * The draft as one string, a line per block and a chip as one letter: what a
 * place is counted in, since Lexical's own points die with their nodes.
 */
export interface Flat {
  text: string
  leaves: Leaf[]
  blocks: Array<{ node: ElementNode; start: number }>
}

export function $flat(): Flat {
  const flat: Flat = { text: '', leaves: [], blocks: [] }
  const visit = (node: LexicalNode) => {
    if ($isElementNode(node)) {
      const children = node.getChildren()
      const line =
        !node.isInline() &&
        (children.length === 0 ||
          children.some((child) => !$isElementNode(child) || child.isInline()))
      if (line) {
        if (flat.blocks.length > 0) flat.text += '\n'
        flat.blocks.push({ node, start: flat.text.length })
      }
      children.forEach(visit)
      return
    }
    const text = $isAttachmentNode(node)
      ? CHIP_MARK
      : $isLineBreakNode(node)
        ? '\n'
        : node.getTextContent()
    flat.leaves.push({ node, start: flat.text.length, length: text.length })
    flat.text += text
  }
  $getRoot().getChildren().forEach(visit)
  return flat
}

export function $offsetOf(flat: Flat, point: PointType): number {
  const node = point.getNode()
  const leaf = flat.leaves.find((each) => each.node.is(node))
  if (leaf) return leaf.start + Math.min(point.offset, leaf.length)
  if (!$isElementNode(node)) return flat.text.length
  const child = node.getChildAtIndex(point.offset)
  const inside = (parent: LexicalNode) => (each: { node: LexicalNode }) =>
    each.node.is(parent) || parent.isParentOf(each.node)
  if (child) {
    const first =
      flat.leaves.find(inside(child)) ?? flat.blocks.find(inside(child))
    if (first) return first.start
  }
  const last = lastOf(flat.leaves, inside(node))
  if (last) return last.start + last.length
  return flat.blocks.find(inside(node))?.start ?? flat.text.length
}

/** `format`: between two styles, the one of the words that are meant. */
export function $pointAt(
  flat: Flat,
  offset: number,
  point: PointType,
  format?: number,
): number {
  const block = lastOf(flat.blocks, ({ start }) => start <= offset)
  if (!block) {
    point.set('root', 0, 'element')
    return 0
  }
  const leaves = flat.leaves.filter(({ node }) => block.node.isParentOf(node))
  const at = (leaf: Leaf) =>
    leaf.start <= offset && offset <= leaf.start + leaf.length
  const texts = leaves.flatMap((leaf) =>
    $isTextNode(leaf.node) && leaf.node.isSimpleText() && at(leaf)
      ? [{ node: leaf.node, start: leaf.start }]
      : [],
  )
  const text = texts.find(({ node }) => node.getFormat() === format) ?? texts[0]
  if (text) {
    point.set(text.node.getKey(), offset - text.start, 'text')
    return text.node.getFormat()
  }
  const leaf = lastOf(leaves, at) ?? leaves.at(-1)
  if (!leaf) {
    point.set(block.node.getKey(), 0, 'element')
    return 0
  }
  const parent = leaf.node.getParentOrThrow()
  const index = leaf.node.getIndexWithinParent()
  const before = offset <= leaf.start
  point.set(parent.getKey(), before ? index : index + 1, 'element')
  return 0
}

/** Select a stretch counted in letters, as `$flat` counts them. */
export function $selectLetters(from: number, to = from): void {
  $select($flat(), from, to)
}

/** The selection in the same count, from its first letter to its last. */
export function $selectedLetters(
  selection = $getSelection(),
): [number, number] | null {
  if (!$isRangeSelection(selection)) return null
  const flat = $flat()
  const a = $offsetOf(flat, selection.anchor)
  const b = $offsetOf(flat, selection.focus)
  return a < b ? [a, b] : [b, a]
}

/**
 * The selection the person sees. Lexical hears of a moved caret by an event it
 * can miss; typing goes by the page then, and so does this.
 */
export function $selectionOnPage(editor: LexicalEditor) {
  const known = $getSelection()
  const page = window.getSelection()
  const root = editor.getRootElement()
  if (!page || !root?.contains(page.anchorNode)) return known
  if (!root.contains(page.focusNode)) return known
  const seen = $createRangeSelectionFromDom(page, editor)
  // The same place: only Lexical knows a style that was just switched on.
  if (!seen || `${$selectedLetters(seen)}` === `${$selectedLetters(known)}`) {
    return known
  }
  const node = seen.anchor.getNode()
  if ($isTextNode(node)) seen.format = node.getFormat()
  return seen
}

export function $select(flat: Flat, from: number, to: number, format?: number) {
  const selection = $createRangeSelection()
  // Without it Lexical would part the styled words it is in.
  selection.format = $pointAt(flat, from, selection.anchor, format)
  $pointAt(flat, to, selection.focus, format)
  $setSelection(selection)
  return selection
}

/** One change of the text: `from` to `to` became `added` letters. */
interface Change {
  from: number
  to: number
  added: number
}

/** The change that typing over `from` to `to` makes, if it is the one made. */
function typedOver(
  was: string,
  is: string,
  from: number,
  to: number,
): Change | null {
  const added = is.length - (was.length - (to - from))
  const fits =
    added >= 0 &&
    was.slice(0, from) === is.slice(0, from) &&
    was.slice(to) === is.slice(from + added)
  return fits ? { from, to, added } : null
}

/**
 * What changed. The letters alone don't tell which of two like ones is new
 * (a space typed before a space), so the caret says it where it can.
 */
export function changeOf(
  was: string,
  is: string,
  caretWas: readonly [number, number] | null,
  caretIs: readonly [number, number] | null,
): Change {
  if (caretWas) {
    const typed = typedOver(was, is, caretWas[0], caretWas[1])
    if (typed) return typed
  }
  const gone = was.length - is.length
  if (caretIs && gone > 0) {
    const deleted = typedOver(was, is, caretIs[0], caretIs[0] + gone)
    if (deleted) return deleted
  }
  const shared = Math.min(was.length, is.length)
  let from = 0
  while (from < shared && was[from] === is[from]) from += 1
  let same = 0
  while (
    same < shared - from &&
    was[was.length - 1 - same] === is[is.length - 1 - same]
  ) {
    same += 1
  }
  return { from, to: was.length - same, added: is.length - same - from }
}

/**
 * Where `position` is when only files came or went, several at once (a pasted
 * prompt whose files could not be had): behind the same letter, and behind the
 * files that still follow it, if it was behind one.
 */
export function amongFiles(
  was: string,
  is: string,
  position: number,
): number | null {
  const letters = (text: string) => text.replaceAll(CHIP_MARK, '')
  if (letters(was) !== letters(is)) return null
  let left = letters(was.slice(0, position)).length
  const behindFile = was[position - 1] === CHIP_MARK
  let at = 0
  while (at < is.length && (left > 0 || (behindFile && is[at] === CHIP_MARK))) {
    if (is[at] !== CHIP_MARK) left -= 1
    at += 1
  }
  return at
}

/** Behind what was put at `position`; `before` it for the end of a selection. */
export function follow(
  position: number,
  change: Change,
  before = false,
): number {
  const { from, to, added } = change
  if (position < from || (before && position === from)) return position
  if (position > to || (position === to && !(before && from === to))) {
    return position + added - (to - from)
  }
  return before ? from : from + added
}

export const isCodeAt = (flat: Flat, offset: number) =>
  $isCodeNode(lastOf(flat.blocks, ({ start }) => start <= offset)?.node)

export interface Range {
  from: number
  to: number
}

/** Where words that were put in are after `change`: with what replaces them whole. */
export function followWords({ from, to }: Range, change: Change): Range {
  // Words that begin the same or end the same are only changed in between.
  const start = change.to > from ? Math.min(from, change.from) : null
  const end = follow(to, change, change.from === change.to)
  return {
    from: start ?? follow(from, change),
    to: change.from < to && change.to >= to ? change.from + change.added : end,
  }
}
