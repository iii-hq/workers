import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

export const isLetter = (char: string | undefined) =>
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

/**
 * Whether a person sent all of `draft`, no notice and no task of a sub-agent.
 * The last message may go on after it: another browser wrote on when it had
 * been read here, even in the middle of a word. An earlier one has to be the
 * same. Spaces don't count, sending puts one beside a file.
 */
export function wasSent(
  draft: DraftContent,
  items: readonly TranscriptItem[],
): boolean {
  const bare = (text: string) => text.replace(/\s/g, '')
  const words = bare(draft.text)
  const sent = transcriptToMessages([...items]).filter(
    (message) =>
      message.role === 'user' &&
      !message.notification &&
      !message.reaction &&
      !message.spawn &&
      !message.validation,
  )
  return sent.some((message, at) => {
    if (message.role !== 'user') return false
    const text = bare(message.content)
    const isLast = at === sent.length - 1
    return (
      (isLast ? text.startsWith(words) : text === words) &&
      draft.files.every((id) =>
        message.attachments?.some((a) => a.attachmentId === id),
      )
    )
  })
}

/** The person's messages among these entries. */
export function sentMessages(items: readonly TranscriptItem[]): DraftContent[] {
  return transcriptToMessages([...items]).flatMap((message) =>
    message.role === 'user'
      ? {
          text: message.content,
          files: (message.attachments ?? []).flatMap(
            (a) => a.attachmentId ?? [],
          ),
        }
      : [],
  )
}
