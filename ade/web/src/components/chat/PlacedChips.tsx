/**
 * The chips of a sent message that stand inside its sentence. The parsed text
 * is shared between messages (`markdownTree`), so it holds only a chip's
 * index; the message provides the chips.
 */

import { createContext, useContext } from 'react'
import { CLOSE, OPEN } from '@/lib/attachments/chip-marks'
import { isImageAttachment } from '@/lib/attachments/images'
import { wordsMarkdown } from '@/lib/markdown-copy'
import type { Attachment } from '@/types/chat'
import { AttachmentChip } from './AttachmentChip'

export interface PlacedChips {
  chips: readonly Attachment[]
  sessionId?: string
  /** Ids of chips whose file is still being stored. */
  pendingIds?: readonly string[]
}

export const PlacedChipsContext = createContext<PlacedChips | null>(null)

/** What a picture's name gets after a send: ` · 45 kb · resized`. */
const SIZE = / · [\d.]+ (?:b|kb|mb)(?: · resized)?$/

export function PlacedChip({ index }: { index: number }) {
  const placed = useContext(PlacedChipsContext)
  const attachment = placed?.chips[index]
  // Text that is not a sent message has no chips: it stays as written.
  if (!placed || !attachment) return `${OPEN}${index}${CLOSE}`
  const picture = isImageAttachment(attachment)
  const name = picture ? attachment.name.replace(SIZE, '') : attachment.name
  return (
    // A picture's name is on a button, which a copy leaves out.
    <span data-markdown-copy={wordsMarkdown(name)} data-copy-text={name}>
      <AttachmentChip
        attachment={{ ...attachment, name }}
        sessionId={placed.sessionId}
        uploading={placed.pendingIds?.includes(attachment.id)}
        appearance={picture ? 'composer' : 'default'}
        className="mx-0.5 bg-background align-middle"
      />
    </span>
  )
}
