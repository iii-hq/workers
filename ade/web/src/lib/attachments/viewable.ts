import type { Attachment } from '@/types/chat'

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes}b`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)}kb`
  return `${(bytes / (1024 * 1024)).toFixed(1)}mb`
}

/**
 * `true` for a picture whose bytes stayed in the store: the transcript read
 * left them out (see `fetchTranscript`) and the chip fetches them itself when
 * it scrolls into view. Needs a session to fetch from — a composer chip
 * restored from a parked draft has an id and no bytes too, but ChatView
 * hydrates that one into a `File` in the background and never passes
 * `sessionId` here.
 */
export function isLazyImage(
  attachment: Attachment,
  sessionId: string | undefined,
): boolean {
  return Boolean(
    sessionId &&
      attachment.attachmentId &&
      attachment.type.startsWith('image/') &&
      attachment.dataUrl === undefined &&
      attachment.file === undefined,
  )
}

/** A picture whose bytes are here or can be fetched. */
export function isViewable(attachment: Attachment, sessionId?: string) {
  return (
    attachment.type.startsWith('image/') &&
    (attachment.dataUrl !== undefined ||
      attachment.file !== undefined ||
      isLazyImage(attachment, sessionId))
  )
}
