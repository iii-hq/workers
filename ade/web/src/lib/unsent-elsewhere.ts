import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

export const isLetter = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char)

/**
 * Where `words` end in a `text` that begins with them, else -1. Spaces don't
 * count: a send can put one between a word and a file's chip (`writeMarks`).
 */
function endOf(words: string, text: string): number {
  let at = 0
  for (const char of words.replace(/\s/g, '')) {
    while (/\s/.test(text[at] ?? '')) at += 1
    if (!text.startsWith(char, at)) return -1
    at += char.length
  }
  return at
}

const backwards = (text: string) => [...text].reverse().join('')

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(text: string, words: string): boolean {
  const begins = (all: string, part: string) => {
    const end = endOf(part, all)
    return end !== -1 && !isLetter(all[end])
  }
  return begins(text, words) || begins(backwards(text), backwards(words))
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
