/**
 * One draft out of what two browser windows wrote. Words are kept twice rather
 * than lost, and what one window wrote over knowingly does not come back.
 */

import {
  draftWithPulledBack,
  missingFromComposer,
} from '@/components/chat/stop-queued'
import type { Attachment } from '@/types/chat'

/** A file the session already stores, as a message to another window carries it. */
export type StoredFile = Pick<
  Attachment,
  'id' | 'name' | 'size' | 'type' | 'offset'
> & {
  attachmentId: string
}

export interface Draft {
  text: string
  files: StoredFile[]
}

/** A version of a draft, as far as it matters to compare it. */
export interface Version {
  text: string
  attachmentIds?: string[]
}

/** What a window wrote, and what it knew when it did. */
export interface Written extends Draft {
  /** The session's draft, as the window last knew it. */
  over: Version
  /** Saves since whose answer has not come: the session may hold these instead. */
  maybe?: Version[]
}

export const storedFiles = (chips: readonly Attachment[]): StoredFile[] =>
  chips.flatMap(({ id, name, size, type, attachmentId, offset }) =>
    attachmentId
      ? [
          {
            id,
            name,
            size,
            type,
            attachmentId,
            ...(offset === undefined ? {} : { offset }),
          },
        ]
      : [],
  )
export const idsOf = (files: readonly StoredFile[]) =>
  files.map((f) => f.attachmentId)
export const versionOf = ({ text, files }: Draft): Version => ({
  text,
  attachmentIds: idsOf(files),
})
export const sameVersion = (one: Version, other: Version) => {
  const [ids = [], others = []] = [one.attachmentIds, other.attachmentIds]
  return (
    one.text === other.text &&
    ids.length === others.length &&
    ids.every((id) => others.includes(id))
  )
}

/** Whether `part` already stands in `text`, as whole words. */
const holds = (text: string, part: string) =>
  missingFromComposer({ id: '', text: part, attachments: [] }, text, []) ===
  null

/** Whether a word of `text` starts at `at`, also where words have no spaces between them. */
const wordStarts = (text: string, at: number) =>
  at === text.length ||
  ('Segmenter' in Intl &&
    new Intl.Segmenter(undefined, { granularity: 'word' })
      .segment(text)
      .containing(at)?.index === at)

/** `text` without the `start` it shares with `other`, unless that ends within a word. */
const withoutStart = (text: string, start: string, other: string) =>
  [text, other].every(
    (words) => words.startsWith(start) && wordStarts(words, start.length),
  )
    ? text.slice(start.length)
    : text

/**
 * `mine` put over `there`: simply the next version where it was written over
 * exactly that, what is there where `mine` changed nothing, both otherwise.
 * The same words are never there twice, nor is a start both went on from.
 * `first`: `mine` goes ahead.
 */
export function joinDrafts(there: Draft, mine: Written, first = false): Draft {
  const { over, maybe = [] } = mine
  const known = [over, ...maybe]
  const text = () => {
    if (known.some((version) => version.text === there.text)) return mine.text
    if (mine.text === over.text || holds(there.text, mine.text))
      return there.text
    if (holds(mine.text, there.text)) return mine.text
    const [ahead, after] = first
      ? [mine.text, there.text]
      : [there.text, mine.text]
    return draftWithPulledBack(withoutStart(after, over.text, ahead), [
      { id: 'ahead', text: ahead },
    ])
  }
  const kept = new Set(idsOf(mine.files))
  const before = new Set(over.attachmentIds)
  // Known before and not in `mine` any more: taken out, or sent.
  const gone = new Set(
    known.flatMap(({ attachmentIds = [] }) =>
      attachmentIds.filter((id) => !kept.has(id)),
    ),
  )
  const still = there.files.filter((f) => !gone.has(f.attachmentId))
  const had = new Set(idsOf(still))
  return {
    text: text(),
    files: [
      ...still,
      ...mine.files.filter(
        // One it had before that is not there: the other window took it out.
        ({ attachmentId: id }) => !had.has(id) && !before.has(id),
      ),
    ],
  }
}
