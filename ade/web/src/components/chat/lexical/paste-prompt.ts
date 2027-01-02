import { $isCodeNode } from '@lexical/code-core'
import {
  $createParagraphNode,
  $getRoot,
  $getSelection,
  $isElementNode,
  $isParagraphNode,
  $isRangeSelection,
  $isTextNode,
  type ElementNode,
  type LexicalNode,
  type TextNode,
} from 'lexical'
import { type PromptPiece, promptPieces } from '@/lib/attachments/placement'
import type { Attachment } from '@/types/chat'
import {
  $createAttachmentNode,
  $insertAttachmentNodes,
  $isAttachmentNode,
} from './AttachmentNode'
import {
  $composerNodesFromMarkdown,
  $exportComposerMarkdown,
  $fillComposerMarkdown,
  CHIP_MARK,
  looksLikeComposerMarkdown,
} from './composer-markdown'
import { $opensNoMenu } from './pasted-trigger'

/** What a chip pasted ahead of its bytes is drawn from once they arrive. */
interface PastedChip {
  id: string
  name: string
  type: string
}

/**
 * Lay a pasted prompt into the draft at the caret: its words, with a chip at
 * each place its `pieces` put one (`promptPieces`). `chipAt(index)` names the
 * chip for the attachment at `index`. The chips go in before their bytes are
 * fetched and show once the composer lists them under the same id.
 *
 * Into an empty line, words that read as markdown become the lists and code
 * blocks they describe, as any paste does (ComposerPastePlugin); a chip that
 * would land inside a code block makes it plain text instead. Returns
 * `false`, having changed nothing, where there is no caret or the caret is
 * in a code block (a chip there would read as code).
 *
 * A draft that is opened again (`isDraft`) is always read that way: one line
 * of it can end in a skill.
 */
export function $insertPromptWithChips(
  pieces: readonly PromptPiece[],
  chipAt: (index: number) => PastedChip,
  isDraft = false,
): boolean {
  const selection = $getSelection()
  if (!$isRangeSelection(selection)) return false
  const block = selection.anchor.getNode().getTopLevelElement()
  if ($isCodeNode(block)) return false
  const chip = (index: number) => {
    const { id, name, type } = chipAt(index)
    return $createAttachmentNode({ id, name, type, size: 0 })
  }
  const text = pieces.map((p) => (p.kind === 'text' ? p.text : '')).join('')
  if (
    $isParagraphNode(block) &&
    block.isEmpty() &&
    (isDraft || looksLikeComposerMarkdown(text)) &&
    !text.includes(CHIP_MARK)
  ) {
    const marked = pieces
      .map((p) => (p.kind === 'text' ? p.text : CHIP_MARK))
      .join('')
    const nodes = $composerNodesFromMarkdown(marked)
    const marks = nodes.flatMap((node) => markedTextNodes(node, false))
    const chips = pieces.flatMap((p) => (p.kind === 'attachment' ? [p] : []))
    if (marks !== null && countMarks(marks) === chips.length) {
      let last: ElementNode = block
      for (const node of nodes) {
        last.insertAfter(node)
        last = node
      }
      block.remove()
      let next = 0
      for (const mark of marks) {
        swapMarks(mark as TextNode, () => chip(chips[next++].index))
      }
      last.selectEnd()
      $opensNoMenu(text)
      return true
    }
  }
  for (const piece of pieces) {
    const current = $getSelection()
    if (!$isRangeSelection(current)) return true
    if (piece.kind === 'text') current.insertRawText(piece.text)
    else current.insertNodes([chip(piece.index)])
  }
  $opensNoMenu(text)
  return true
}

/**
 * Replace the draft with `text`, each chip where its `offset` puts it. Next
 * to a code block's fence a chip would break the block, so there they lead
 * the draft instead, as restored chips without a place do.
 */
export function $fillPromptWithChips(
  text: string,
  chips: readonly Attachment[],
): void {
  const root = $getRoot()
  const shape = () => [
    $exportComposerMarkdown(),
    ...root.getChildren().map((block) => block.getType()),
  ]
  $fillComposerMarkdown(text)
  const wanted = shape().join('\n')
  const line = $createParagraphNode()
  root.clear().append(line)
  line.select()
  $insertPromptWithChips(
    promptPieces(
      text,
      chips.map((a) => a.offset),
    ),
    (index) => chips[index],
    true,
  )
  if (shape().join('\n') === wanted) return
  $fillComposerMarkdown(text)
  $insertAttachmentNodes(chips, 'start')
}

/**
 * The text nodes under `node` that hold `CHIP_MARK`, in reading order. A
 * mark inside a code block poisons the lot: `[null]` is returned for it and
 * `countMarks` turns that into a mismatch.
 */
function markedTextNodes(
  node: LexicalNode,
  inCode: boolean,
): Array<TextNode | null> {
  if ($isTextNode(node)) {
    if (!node.getTextContent().includes(CHIP_MARK)) return []
    return [inCode ? null : node]
  }
  if (!$isElementNode(node)) return []
  const code = inCode || $isCodeNode(node)
  return node.getChildren().flatMap((child) => markedTextNodes(child, code))
}

function countMarks(nodes: Array<TextNode | null>): number {
  let count = 0
  for (const node of nodes) {
    if (node === null) return -1
    count += node.getTextContent().split(CHIP_MARK).length - 1
  }
  return count
}

/** Replace each `CHIP_MARK` in `node`, in order, with the chip `make` gives. */
function swapMarks(node: TextNode, make: () => LexicalNode): void {
  let current: TextNode | undefined = node
  while (current) {
    const at = current.getTextContent().indexOf(CHIP_MARK)
    if (at < 0) return
    const parts: TextNode[] = current.splitText(at, at + 1)
    const mark = at === 0 ? parts[0] : parts[1]
    current = at === 0 ? parts[1] : parts[2]
    mark.replace(make())
  }
}

/** The ids of every attachment chip in the draft. */
export function $attachmentIdsInDraft(): Set<string> {
  const ids = new Set<string>()
  const walk = (node: LexicalNode) => {
    if ($isAttachmentNode(node)) ids.add(node.getId())
    else if ($isElementNode(node)) node.getChildren().forEach(walk)
  }
  walk($getRoot())
  return ids
}
