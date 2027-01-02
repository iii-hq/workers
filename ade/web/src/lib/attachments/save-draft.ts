import { errText } from '@/lib/errors'
import { setSessionDraft } from '@/lib/sessions/api'
import type { Attachment } from '@/types/chat'
import { draftWords } from './draft-attachments'

/** A draft on its way to its session. */
export interface DraftToSave {
  text: string
  /** Its files where they stand in `text`. */
  chips: readonly Attachment[]
  /** Missing: the session keeps the files it has. */
  attachmentIds?: string[]
}

/**
 * Save a draft, and answer what the session has of it now: `words` is `text`
 * with a mark where each file stands (`draftWords`).
 *
 * A file can be gone over there: deleted from another tab, or brought back
 * with Undo after its copy was. The session refuses a list that names it, and
 * the words along with the list; a save without one leaves a mark that nothing
 * belongs to. In both cases the draft is saved again without that file, or as
 * plain words when nobody says which one it is.
 */
export async function saveDraft(
  id: string,
  { text, chips, attachmentIds }: DraftToSave,
): Promise<{ words: string; attachmentIds?: string[] }> {
  const gone = new Set<string>()
  for (;;) {
    const left = chips.filter((a) => !gone.has(a.attachmentId ?? ''))
    const words = draftWords(text, left)
    const ids = attachmentIds?.filter((file) => !gone.has(file))
    const lacking: string[] = []
    try {
      const kept = await setSessionDraft(id, words || null, ids)
      if (words === text) return { words, attachmentIds: ids }
      const files = new Set(kept.attachments.map((a) => a.attachment_id))
      for (const { attachmentId, offset } of left)
        if (attachmentId && offset !== undefined && !files.has(attachmentId))
          lacking.push(attachmentId)
      if (lacking.length === 0) return { words, attachmentIds: ids }
    } catch (error) {
      const why = errText(error)
      if (!ids || !why.includes('session/invalid_request')) throw error
      const named = /unknown attachment ([^\s;]+)/.exec(why)?.[1]
      if (!named || !ids.includes(named)) {
        await setSessionDraft(id, text || null)
        return { words: text }
      }
      lacking.push(named)
    }
    for (const file of lacking) gone.add(file)
  }
}
