import type { Message, UserMessage } from '@/types/chat'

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

const NOWHERE: ReadonlySet<number> = new Set()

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
      // Several files at one place have one each.
      for (let to = at; added.has(to); to++)
        if (text[to + 1] === words[n]) next.add(to + 2)
    }
    ends = next
  }
  return ends
}

/** `text` is `words`, or they begin or end it: written on, or under a quote. */
function hasWords(text: string, words: string, added = NOWHERE): boolean {
  if (words === '') return true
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

/** The spaces of a sent message that can be the send's own: it puts one between
 *  a word and a file right behind it (`writeMarks`). Only beside `files`. */
function spacesBeforeFiles(
  { content, attachments = [] }: UserMessage,
  files: readonly string[],
) {
  const lead = content.length - content.trimStart().length
  return new Set<number>(
    attachments.flatMap(({ offset, attachmentId = '' }) =>
      offset !== undefined &&
      content[offset - 1] === ' ' &&
      files.includes(attachmentId)
        ? [offset - 1 - lead]
        : [],
    ),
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
      hasWords(
        message.content.trim(),
        draft.text.trim(),
        spacesBeforeFiles(message, draft.files),
      ) && draft.files.every((id) => files.includes(id))
    )
  })
}

/**
 * A draft that stayed here after a break though the session has none any more
 * and nobody sent it. Nothing of it is saved until somebody writes on here.
 * A `copy` was only read here, `own` words were written here.
 */
export type KeptDraft = 'copy' | 'own'

export interface DraftFacts {
  /** What this tab holds unsent now. */
  here: DraftContent
  /** What the session held before the break, as it last confirmed it. */
  confirmed: DraftContent
  /** Saves since then whose answer is missing: each may have arrived. */
  attempts: readonly DraftContent[]
  /** What the session holds now. */
  there: DraftContent
  /** What is here stayed after an earlier break, and nobody wrote on. */
  kept?: KeptDraft
}

/** A draft the session had is not there any more, and another one may be: was
 *  what is here sent? Only then the messages have to be read. */
export function asksIfSent({
  here,
  confirmed,
  attempts,
  there,
  kept,
}: DraftFacts): boolean {
  if (kept)
    return (
      !isEmptyDraft(here) &&
      (isEmptyDraft(there) || (kept === 'own' && !isSameDraft(here, there)))
    )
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
 * `sent`: it stands in a message that was sent since the break. Without one
 * the words stay: sent twice is better than lost.
 */
export function draftAfterBreak(
  facts: DraftFacts,
  sent: boolean,
): 'done' | 'take' | 'save' | 'join' | 'keep' {
  const { here, confirmed, attempts, there, kept } = facts
  if (isSameDraft(here, there)) return 'done'
  if (asksIfSent(facts)) {
    if (sent) return 'take'
    if (isEmptyDraft(there)) {
      if (!kept && !isSameDraft(here, confirmed)) return 'save'
      return 'keep'
    }
  }
  if (kept) return kept === 'copy' ? 'take' : 'join'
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
