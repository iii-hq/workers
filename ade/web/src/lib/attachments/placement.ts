/**
 * Where each attachment sits among the words of a prompt.
 *
 * A chip is written into the draft where the person put it ("compare
 * [a.png] with [b.png]"), but the words and the files used to travel apart:
 * the text as one block, every file after it. A copy, a paste or a read of
 * the transcript then had nothing to put the chips back by, and they all
 * landed at the start.
 *
 * The place is an `offset`: a UTF-16 index into the prompt's text, the chip
 * standing just before the character there. The composer records it on
 * send; the send lays each `file` reference between the text blocks at that
 * point (`placeFileBlocks`), so the transcript itself keeps it and a read
 * gets it back from block order (`entry-mapper`); the clipboard carries it
 * beside the plain text (`prompt-clipboard`), and a paste cuts the text at
 * it again (`promptPieces`).
 */

import type { Attachment } from '@/types/chat'
import type { FileBlock } from './store'

/** A usable offset: a whole, non-negative index. */
export function isOffset(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

/**
 * `attachments` with each known offset moved `by` characters, for words put
 * ahead of the prompt after the composer measured it (a side chat's quote).
 */
export function shiftOffsets(
  attachments: readonly Attachment[],
  by: number,
): Attachment[] {
  if (by === 0) return [...attachments]
  return attachments.map((a) =>
    isOffset(a.offset) ? { ...a, offset: a.offset + by } : a,
  )
}

/** One run of a prompt: words, or the attachment at `index` in its list. */
export type PromptPiece =
  | { kind: 'text'; text: string }
  | { kind: 'attachment'; index: number }

/**
 * `text` cut at each attachment's offset, in reading order. An offset past
 * the end is the end; an attachment without one goes first, where the
 * prompt begins, as every chip did before offsets existed. Attachments at
 * the same place keep their list order. Empty runs are left out.
 */
export function promptPieces(
  text: string,
  offsets: readonly (number | undefined)[],
): PromptPiece[] {
  const placed = offsets
    .map((offset, index) => ({
      index,
      at: isOffset(offset) ? Math.min(offset, text.length) : 0,
    }))
    .sort((a, b) => a.at - b.at || a.index - b.index)
  const pieces: PromptPiece[] = []
  let cursor = 0
  for (const { index, at } of placed) {
    if (at > cursor) pieces.push({ kind: 'text', text: text.slice(cursor, at) })
    cursor = Math.max(cursor, at)
    pieces.push({ kind: 'attachment', index })
  }
  if (cursor < text.length) {
    pieces.push({ kind: 'text', text: text.slice(cursor) })
  }
  return pieces
}

/** A `file` reference and, on this side of the wire only, where it sat. */
export type PlacedFileBlock = FileBlock & { offset?: number }

type TextBlock = { type: 'text'; text: string }

function wireBlock({ offset, ...block }: PlacedFileBlock): FileBlock {
  void offset
  return block
}

/**
 * The prompt's text blocks with the `file` references that sat inside it
 * laid between them (`lead`), and the references that go after everything
 * as before (`rest`): those at the end of the text or with no known place.
 *
 * No text block is blank (a provider refuses one): words between two chips
 * that are only spaces stay with the words after them, so the second chip
 * moves up to the first. A prompt that cannot be cut that way goes whole,
 * every reference in `rest`, exactly as a send without offsets. A prompt
 * with no words (a picture sent alone) has no text block at all.
 */
export function placeFileBlocks(
  prompt: string,
  files: readonly PlacedFileBlock[],
): { lead: Array<TextBlock | FileBlock>; rest: FileBlock[] } {
  const blank = prompt.trim() === ''
  const whole = {
    lead: blank ? [] : [{ type: 'text' as const, text: prompt }],
    rest: files.map(wireBlock),
  }
  const inside = files
    .map((block, index) => ({ block, index }))
    .filter(
      ({ block }) => isOffset(block.offset) && block.offset < prompt.length,
    )
    .sort(
      (a, b) =>
        (a.block.offset as number) - (b.block.offset as number) ||
        a.index - b.index,
    )
  if (inside.length === 0 || blank) return whole
  const lead: Array<TextBlock | FileBlock> = []
  let cursor = 0
  for (const { block } of inside) {
    const at = block.offset as number
    const run = prompt.slice(cursor, at)
    if (run.trim() !== '') {
      lead.push({ type: 'text', text: run })
      cursor = at
    }
    lead.push(wireBlock(block))
  }
  const tail = prompt.slice(cursor)
  if (tail.trim() === '') return whole
  lead.push({ type: 'text', text: tail })
  const placed = new Set(inside.map(({ block }) => block))
  return {
    lead,
    rest: files.filter((block) => !placed.has(block)).map(wireBlock),
  }
}
