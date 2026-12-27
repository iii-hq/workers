/**
 * The chips of a sent message that stand inside its sentence. The parsed text
 * is shared between messages (`markdownTree`), so it holds only a chip's
 * index; the message provides the chips.
 */

import { createContext, useContext } from 'react'
import { CLOSE, OPEN } from '@/lib/attachments/chip-marks'
import type { Attachment } from '@/types/chat'
import { AttachmentChip } from './AttachmentChip'

export interface PlacedChips {
  chips: readonly Attachment[]
  names: ReadonlyMap<string, string>
  sessionId?: string
  /** Ids of chips whose file is still being stored. */
  pendingIds?: readonly string[]
}

export const PlacedChipsContext = createContext<PlacedChips | null>(null)

export function PlacedChip({ index }: { index: number }) {
  const placed = useContext(PlacedChipsContext)
  const attachment = placed?.chips[index]
  // Text that is not a sent message has no chips: it stays as written.
  if (!placed || !attachment) return `${OPEN}${index}${CLOSE}`
  const name = placed.names.get(attachment.id)
  return (
    <AttachmentChip
      attachment={attachment}
      sessionId={placed.sessionId}
      uploading={placed.pendingIds?.includes(attachment.id)}
      appearance={name ? 'composer' : 'default'}
      label={name}
      className="mx-0.5 bg-background align-middle"
    />
  )
}
