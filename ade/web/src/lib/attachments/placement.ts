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
 * point (`placeBlocks`), so the transcript itself keeps it and a read
 * gets it back from block order (`entry-mapper`); the clipboard carries it
 * beside the plain text (`prompt-clipboard`), and a paste cuts the text at
 * it again (`promptPieces`).
 */

import type { Attachment } from '@/types/chat'
import type { AttachmentImageBlock } from './shared'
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

/** A chat title has no chips. Put just their names back into the sentence. */
export function withPlacedNames(
  text: string,
  attachments: readonly Attachment[] = [],
): string {
  const files = attachments.filter(
    (file) => isOffset(file.offset) && !file.trailing,
  )
  if (!files.length) return text
  const pieces = promptPieces(
    text,
    files.map((file) => file.offset),
  )
  let title = ''
  for (const piece of pieces) {
    const part = piece.kind === 'text' ? piece.text : files[piece.index].name
    // The composer trims the outer spaces, and adjacent chips share a place.
    if (/[^\s([{]$/.test(title) && !/^[\s.,!?:;)\]}]/.test(part)) title += ' '
    title += part
  }
  return title
}

/**
 * `attachments` in the order their chips stand in the draft (`ids`), the ones
 * it does not hold last. The list itself is in the order they were added, and
 * the model reads the pictures in the order they are sent.
 */
export function chipsInOrder(
  attachments: readonly Attachment[],
  ids: readonly string[],
): Attachment[] {
  const of = ({ id }: Attachment) => {
    const at = ids.indexOf(id)
    return at < 0 ? ids.length : at
  }
  return [...attachments].sort((a, b) => of(a) - of(b))
}

/** A `file` reference and, on this side of the wire only, where it sat. */
export type PlacedFileBlock = FileBlock & { offset?: number }

/** A picture and, on this side of the wire only, where its chip sat. */
export type PlacedImageBlock = AttachmentImageBlock & { offset?: number }

type TextBlock = { type: 'text'; text: string }
type PlacedBlock = PlacedFileBlock | PlacedImageBlock
export type WireBlock = TextBlock | FileBlock | AttachmentImageBlock

/**
 * The prompt's text blocks with the attachments that have a place laid between
 * them (`lead`), and the ones without a place, which go after everything
 * (`rest`).
 *
 * A picture stands right behind the reference to its stored original, so the
 * model sees it where it is spoken of. One that could not be stored has no
 * reference and takes the place itself.
 *
 * No text block is blank (a provider refuses one): words between two chips
 * that are only spaces stay with the words after them, so the second chip
 * moves up to the first. A prompt with no words (a picture sent alone) has no
 * text block at all.
 */
export function placeBlocks(
  prompt: string,
  files: readonly PlacedFileBlock[],
  images: readonly PlacedImageBlock[] = [],
): { lead: WireBlock[]; rest: WireBlock[] } {
  const stored = new Set(files.map((file) => file.attachment_id))
  const pictures = new Map<string, PlacedImageBlock>()
  // Both lists are in the order of the draft: a picture without a reference
  // stands in front of the next one that has one.
  const blocks: PlacedBlock[] = [...files]
  let next = blocks.length
  for (const image of [...images].reverse()) {
    const id = image.attachment_id
    if (id && stored.has(id)) {
      pictures.set(id, image)
      next = blocks.findIndex(
        (block) => block.type === 'file' && block.attachment_id === id,
      )
    } else {
      blocks.splice(next, 0, image)
    }
  }
  const wire = ({ offset, ...block }: PlacedBlock): WireBlock[] => {
    void offset
    if (block.type !== 'file') return [block]
    // Once, behind its first reference.
    const picture = pictures.get(block.attachment_id)
    pictures.delete(block.attachment_id)
    return picture ? [block, ...wire(picture)] : [block]
  }
  const lead: WireBlock[] = []
  let cursor = 0
  const words = (to: number) => {
    const run = prompt.slice(cursor, to)
    if (run.trim() === '') return
    lead.push({ type: 'text', text: run })
    cursor = to
  }
  const place = ({ offset }: PlacedBlock) => (isOffset(offset) ? offset : null)
  for (const block of blocks
    .filter((block) => place(block) !== null)
    .sort((a, b) => (place(a) ?? 0) - (place(b) ?? 0))) {
    words(place(block) ?? 0)
    lead.push(...wire(block))
  }
  words(prompt.length)
  return {
    lead,
    rest: blocks.filter((block) => place(block) === null).flatMap(wire),
  }
}
