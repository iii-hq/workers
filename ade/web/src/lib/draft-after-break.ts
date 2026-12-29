import type { Message } from '@/types/chat'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

export interface SentMessage extends DraftContent {
  id: string
}

/** The person's messages, oldest first. */
export function sentMessages(messages: readonly Message[]): SentMessage[] {
  return messages.flatMap((message) =>
    message.role === 'user'
      ? [
          {
            id: message.id,
            text: message.content,
            files: (message.attachments ?? []).flatMap(
              (a) => a.attachmentId ?? [],
            ),
          },
        ]
      : [],
  )
}

const isLetter = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char)

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(text: string, words: string): boolean {
  return (
    (text.startsWith(words) && !isLetter(text[words.length])) ||
    (text.endsWith(words) && !isLetter(text.at(-words.length - 1)))
  )
}

const isEmpty = ({ text, files }: DraftContent) =>
  text.trim() === '' && files.length === 0

/** Nothing of `draft` is lost without it: all of it is in `other`. */
const isIn = (draft: DraftContent, other: DraftContent) =>
  hasWords(other.text.trim(), draft.text.trim()) &&
  draft.files.every((id) => other.files.includes(id))

export interface DraftFacts {
  /** What this tab holds unsent. */
  here: DraftContent
  /** What the session holds unsent by now. */
  there: DraftContent
  /** What is here has not reached the session, as far as this tab knows. */
  unsaved: boolean
  /** The person's newest messages, and whether there are older entries. */
  sent: readonly SentMessage[]
  hasMore: boolean
  /** The messages an open chat had when the connection went. A closed one
   *  hears of none, so it can't tell a new one from an old one. */
  known: ReadonlySet<string> | undefined
}

/**
 * What to do with a chat's draft after a break in the connection, in which
 * another device may have sent it or written on.
 *
 * - `take` what the session holds. What was sent goes with that: left here, it
 *   could be sent twice.
 * - `save` what is here: the session never got it.
 * - `join`: both were written on. The next key here would save over theirs.
 * - `leave` it as it is, also in doubt.
 */
export function draftAfterBreak({
  here,
  there,
  unsaved,
  sent,
  hasMore,
  known,
}: DraftFacts): 'take' | 'save' | 'join' | 'leave' {
  if (isEmpty(here)) {
    if (isEmpty(there)) return 'leave'
    // Sent from here, and only emptying the session's was lost.
    const wasSent = unsaved && sent.some((message) => isIn(there, message))
    return wasSent ? 'save' : 'take'
  }
  const had = known && known.size > 0 ? known : undefined
  const matches = sent.filter((message) => isIn(here, message))
  const isNew = matches.some(({ id }) => !had?.has(id))
  if (!unsaved) return isNew || !isEmpty(there) ? 'take' : 'leave'
  // Never saved, it may only repeat an older message: no reason to drop it.
  if (matches.length > 0 && !had) return 'leave'
  if (isNew) return 'take'
  // Only with a message from before the break in view is every later one, too:
  // else it may have been sent further up.
  const seesAll = !hasMore || sent.some(({ id }) => had?.has(id))
  if (!seesAll) return 'leave'
  const isOurs =
    here.text.startsWith(there.text) &&
    there.files.every((id) => here.files.includes(id))
  return isOurs ? 'save' : 'join'
}
