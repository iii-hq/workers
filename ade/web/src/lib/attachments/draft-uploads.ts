/**
 * What became of the uploads a draft started.
 *
 * A file is stored as soon as it is attached. A message sent before the
 * composer knows the stored id takes that upload over instead of storing the
 * file a second time: the chip has left the draft by then, but its copy is
 * wanted.
 */

import type { Attachment } from '@/types/chat'
import type { DraftAttachmentChangeReason } from './draft-attachments'
import { linkStoredAttachments, type UploadedAttachments } from './store'

export interface DraftUploads {
  /** Store `chip`, or join the upload of it there is already. */
  start(
    chip: Attachment,
    upload: () => Promise<UploadedAttachments>,
  ): Promise<UploadedAttachments>
  /** The chips of a draft changed: sent, taken out by hand or put back. */
  changed(
    previous: readonly Attachment[],
    next: readonly Attachment[],
    reason: DraftAttachmentChangeReason,
  ): void
  /**
   * A chip is stored. `true` when nobody wants the copy: the chip has left the
   * draft (`inDraft`), and not with a message.
   */
  stored(chipId: string, inDraft: boolean): boolean
  /** A chip could not be stored; the next try starts afresh. */
  failed(chipId: string): void
  /** A message's files, with the ids of the uploads it takes over. */
  take(attachments: Attachment[]): Promise<Attachment[]>
}

export function createDraftUploads(): DraftUploads {
  const uploads = new Map<
    string,
    { result: Promise<UploadedAttachments>; over: boolean; sent: boolean }
  >()
  return {
    start(chip, upload) {
      const known = uploads.get(chip.id)
      if (known) return known.result
      const result = upload()
      uploads.set(chip.id, { result, over: false, sent: false })
      return result
    },
    changed(previous, next, reason) {
      const kept = new Set(next.map(({ id }) => id))
      for (const id of kept) {
        const upload = uploads.get(id)
        if (upload) upload.sent = false
      }
      for (const { id } of previous) {
        const upload = kept.has(id) ? undefined : uploads.get(id)
        if (!upload) continue
        if (reason === 'submit') upload.sent = true
        // Its copy goes with it. One still on its way goes in `stored`.
        else if (upload.over) uploads.delete(id)
      }
    },
    stored(chipId, inDraft) {
      const upload = uploads.get(chipId)
      // A message has it already.
      if (!upload) return false
      upload.over = true
      if (inDraft || upload.sent) return false
      uploads.delete(chipId)
      return true
    },
    failed(chipId) {
      uploads.delete(chipId)
    },
    async take(attachments) {
      const taken = attachments.flatMap(({ id }) => {
        const upload = uploads.get(id)
        uploads.delete(id)
        return upload ? [upload.result] : []
      })
      const results = await Promise.all(taken)
      return linkStoredAttachments(
        attachments,
        results.flatMap(({ uploaded }) => uploaded),
      )
    },
  }
}
