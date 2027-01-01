import { errText } from '@/lib/errors'
import { setSessionDraft } from '@/lib/sessions/api'

/** A draft on its way to its session. */
export interface DraftToSave {
  text: string
  /** `text` with a mark where each file stands (`draftWords`). */
  words: string
  /** The stored files that have a mark in `words`. */
  marked: readonly string[]
  /** Missing: the session keeps the files it has. */
  attachmentIds?: string[]
}

/**
 * Save a draft, and answer what the session has of it now.
 *
 * A file can be gone over there: deleted from another tab, or brought back
 * with Undo after its copy was. The session refuses a list that names it, and
 * the words along with the list; a save without one leaves a mark that nothing
 * belongs to. In both cases the plain words are saved once more.
 */
export async function saveDraft(
  id: string,
  { text, words, marked, attachmentIds }: DraftToSave,
): Promise<{ words: string; attachmentIds?: string[] }> {
  try {
    const kept = await setSessionDraft(id, words || null, attachmentIds)
    if (words === text) return { words, attachmentIds }
    const files = new Set(kept.attachments.map((a) => a.attachment_id))
    if (marked.every((file) => files.has(file))) return { words, attachmentIds }
  } catch (error) {
    const isRefused = errText(error).includes('session/invalid_request')
    if (!isRefused || !attachmentIds) throw error
  }
  await setSessionDraft(id, text || null)
  return { words: text }
}
