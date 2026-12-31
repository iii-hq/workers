import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

const isLetter = (char: string | undefined) =>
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

/**
 * What `text` has besides `words`, which begin or end it: written on, or under
 * a quote. Null when it does not have them there as whole words.
 */
export function textBesides(text: string, words: string): string | null {
  const behind = (all: string, part: string) => {
    const end = endOf(part, all)
    return end === -1 || isLetter(all[end]) ? null : all.slice(end)
  }
  const after = behind(text, words)
  if (after !== null) return after.trim()
  const before = behind(backwards(text), backwards(words))
  return before === null ? null : backwards(before).trim()
}

/** Nothing of `draft` is lost without it: each part is in one of `others`. */
export function isDraftIn(
  draft: DraftContent,
  ...others: readonly DraftContent[]
): boolean {
  const words = draft.text.trim()
  return (
    (words === '' ||
      others.some((other) => textBesides(other.text.trim(), words) !== null)) &&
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
