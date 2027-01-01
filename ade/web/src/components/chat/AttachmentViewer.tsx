import { isViewable } from '@/lib/attachments/viewable'
import type { Attachment } from '@/types/chat'
import { ExpandedImageDialog } from './pictures/ExpandedImageDialog'

export function AttachmentViewer({
  pictures,
  first,
  sessionId,
  open,
  onOpenChange,
  onDraw,
}: {
  pictures: readonly Attachment[]
  first: Attachment
  sessionId?: string
  open: boolean
  onOpenChange: (open: boolean) => void
  onDraw?: (id: string) => void
}) {
  if (!open) return null
  const images = pictures
    .filter((one) => isViewable(one, sessionId))
    .map((attachment) => ({
      attachment,
      sessionId,
      name: attachment.name,
      mimeType: attachment.type,
      draw: onDraw && attachment.file ? () => onDraw(attachment.id) : undefined,
    }))
  const index = images.findIndex(
    (item) =>
      item.attachment.id === first.id ||
      (first.attachmentId &&
        item.attachment.attachmentId === first.attachmentId),
  )
  return (
    <ExpandedImageDialog
      preview={{ images, index: Math.max(index, 0) }}
      onClose={() => onOpenChange(false)}
    />
  )
}
