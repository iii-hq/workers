import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

const isLetter = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char)

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(text: string, words: string): boolean {
  if (text === words) return true
  return (
    (text.startsWith(words) && !isLetter(text[words.length])) ||
    (text.endsWith(words) && !isLetter(text.at(-words.length - 1)))
  )
}

/** Nothing of `draft` is lost without it: each part is in one of `others`. */
export function isDraftIn(
  draft: DraftContent,
  ...others: readonly DraftContent[]
): boolean {
  const words = draft.text.trim()
  return (
    (words === '' ||
      others.some((other) => hasWords(other.text.trim(), words))) &&
    draft.files.every((id) => others.some((other) => other.files.includes(id)))
  )
}

/** The person's newest message among these entries. */
export function newestSent(
  items: readonly TranscriptItem[],
): DraftContent | undefined {
  const sent = transcriptToMessages([...items])
    .filter((message) => message.role === 'user')
    .at(-1)
  if (sent?.role !== 'user') return undefined
  return {
    text: sent.content,
    files: (sent.attachments ?? []).flatMap((a) => a.attachmentId ?? []),
  }
}
