import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
  /** Of a sent message: spaces the send may have added, each in front of a
   *  file (`writeMarks`). `at` counts in the trimmed text. */
  added?: readonly { at: number; file: string }[]
}

export const isLetter = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char)

/** Where `words` can end in `text` when they begin at `start`. At `added` it
 *  may have characters that they don't. */
function endsOf(
  words: string,
  text: string,
  start: number,
  added: ReadonlySet<number>,
): ReadonlySet<number> {
  let ends = new Set([start])
  for (let n = 0; n < words.length && ends.size > 0; n++) {
    const next = new Set<number>()
    for (const at of ends) {
      if (text[at] === words[n]) next.add(at + 1)
      // Several in a row stand in front of files right behind a command.
      for (let to = at; added.has(to); to++)
        if (text[to + 1] === words[n]) next.add(to + 2)
    }
    ends = next
  }
  return ends
}

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(
  text: string,
  words: string,
  added: ReadonlySet<number>,
): boolean {
  for (const end of endsOf(words, text, 0, added))
    if (!isLetter(text[end])) return true
  const last = text.length - words.length
  for (let start = Math.max(0, last - added.size); start <= last; start++)
    if (
      !isLetter(text[start - 1]) &&
      endsOf(words, text, start, added).has(text.length)
    )
      return true
  return false
}

/** Nothing of `draft` is lost without it: each part is in one of `others`. */
export function isDraftIn(
  draft: DraftContent,
  ...others: readonly DraftContent[]
): boolean {
  const words = draft.text.trim()
  // Only beside a file of the draft's own: any other space is the person's.
  const own = ({ added = [] }: DraftContent) =>
    new Set(
      added.flatMap(({ at, file }) => (draft.files.includes(file) ? at : [])),
    )
  return (
    (words === '' ||
      others.some((other) => hasWords(other.text.trim(), words, own(other)))) &&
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
  return transcriptToMessages([...items]).flatMap((message) => {
    if (message.role !== 'user') return []
    const { content, attachments = [] } = message
    const lead = content.length - content.trimStart().length
    return {
      text: content,
      files: attachments.flatMap((a) => a.attachmentId ?? []),
      added: attachments.flatMap(({ offset, attachmentId: file }) =>
        file && offset !== undefined && content[offset - 1] === ' '
          ? { at: offset - 1 - lead, file }
          : [],
      ),
    }
  })
}
