import type { Message } from '@/types/chat'

/** What waits in a chat's composer, or went out of it: words and stored files. */
export interface DraftContent {
  text: string
  files: readonly string[]
}

export const isEmptyDraft = ({ text, files }: DraftContent) =>
  text.trim() === '' && files.length === 0

export const isSameDraft = (a: DraftContent, b: DraftContent) =>
  a.text.trim() === b.text.trim() &&
  a.files.length === b.files.length &&
  a.files.every((id) => b.files.includes(id))

const isLetter = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char)

const endsWithWords = (text: string, words: string) =>
  text.endsWith(words) && !isLetter(text.at(-words.length - 1))

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(text: string, words: string): boolean {
  return (
    words === '' ||
    (text.startsWith(words) && !isLetter(text[words.length])) ||
    endsWithWords(text, words)
  )
}

/** Written by a person, not by an agent, an observer or a reaction. */
export const isFromPerson = (message: Message) =>
  message.role === 'user' &&
  !message.notification &&
  !message.reaction &&
  !message.spawn &&
  !message.validation

/** Whether a person sent all of `draft` in one of these messages. */
export function isDraftSent(
  draft: DraftContent,
  messages: readonly Message[],
): boolean {
  return messages.some((message) => {
    if (message.role !== 'user' || !isFromPerson(message)) return false
    const files = message.attachments?.map((a) => a.attachmentId) ?? []
    return (
      hasWords(message.content.trim(), draft.text.trim()) &&
      draft.files.every((id) => files.includes(id))
    )
  })
}

export interface DraftFacts {
  /** What this tab holds unsent now. */
  here: DraftContent
  /** What the session held before the break, as it last confirmed it. */
  confirmed: DraftContent
  /** Saves since then whose answer is missing: each may have arrived. */
  attempts: readonly DraftContent[]
  /** What the session holds now. */
  there: DraftContent
}

/** A draft the session had is not there any more, and another one may be: was
 *  what is here sent? Only then the messages have to be read. */
export function asksIfSent({
  here,
  confirmed,
  attempts,
  there,
}: DraftFacts): boolean {
  const had = [confirmed, ...attempts]
  if (isEmptyDraft(here) || had.every(isEmptyDraft)) return false
  if (isEmptyDraft(there)) return true
  // Only where both changed: else it is clear which of them counts.
  return (
    !isSameDraft(here, confirmed) &&
    ![here, ...had].some((draft) => isSameDraft(draft, there))
  )
}

/**
 * What to do with a chat's draft after a break in the connection, in which
 * another device may have sent it, emptied it or written on.
 *
 * - `done`: both hold the same.
 * - `take` what the session holds: only that one changed, or what is here was
 *   sent. Left here, it could be sent twice.
 * - `save` what is here: only this one changed.
 * - `join`: both changed. The next key here would save over theirs.
 * - `keep` it here only: another device emptied it, and nobody sent it.
 *
 * `sent`: whether it was sent since the break, `undefined` when that can't be
 * told. Then a draft the session had and has no more goes, and words it never
 * had stay.
 */
export function draftAfterBreak(
  facts: DraftFacts,
  sent: boolean | undefined,
): 'done' | 'take' | 'save' | 'join' | 'keep' {
  const { here, confirmed, attempts, there } = facts
  if (isSameDraft(here, there)) return 'done'
  if (asksIfSent(facts)) {
    if (sent) return 'take'
    if (isEmptyDraft(there)) {
      if (!isSameDraft(here, confirmed)) return 'save'
      return sent === false ? 'keep' : 'take'
    }
  }
  if ([confirmed, ...attempts].some((draft) => isSameDraft(draft, there)))
    return 'save'
  if (isSameDraft(here, confirmed) || isEmptyDraft(here)) return 'take'
  return 'join'
}

/** One text of what both devices made of `before`; theirs comes first. */
export function joinTexts(before: string, here: string, there: string): string {
  if (!there.trim() || hasWords(here, there.trim())) return here
  if (!here.trim() || hasWords(there, here.trim())) return there
  // Only the end written here is new. It goes where it was written, or it
  // would end another sentence.
  if (before.trim() && here.startsWith(before) && endsWithWords(there, before))
    return there + here.slice(before.length)
  return `${there}\n\n${here}`
}
