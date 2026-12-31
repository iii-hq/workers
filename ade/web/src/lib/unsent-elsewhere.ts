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

/** The last message a person sent, no notice and no task of a sub-agent. */
export function newestSent(
  items: readonly TranscriptItem[],
): DraftContent | undefined {
  const own = transcriptToMessages([...items])
    .filter(
      (message) =>
        message.role === 'user' &&
        !message.notification &&
        !message.reaction &&
        !message.spawn &&
        !message.validation,
    )
    .at(-1)
  return own?.role === 'user'
    ? {
        text: own.content,
        files: (own.attachments ?? []).flatMap((a) => a.attachmentId ?? []),
      }
    : undefined
}

/**
 * Whether `sent` holds all of `draft`, which another browser went on writing
 * after it was read here: it may end in the middle of a word. Spaces don't
 * count, sending puts one beside a file.
 */
export function isBegunIn(
  draft: DraftContent,
  sent: DraftContent | undefined,
): boolean {
  const bare = (text: string) => text.replace(/\s/g, '')
  return (
    sent !== undefined &&
    bare(sent.text).startsWith(bare(draft.text)) &&
    draft.files.every((id) => sent.files.includes(id))
  )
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
