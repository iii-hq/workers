// From T3 Code (MIT), see ade/NOTICE.
import { createPrefStore } from '@iii-workers/editor-prefs'
import { type History, NO_HISTORY } from '@/components/writing/versions'
import type { Item, LineComment, OnLines } from '../../types'

export interface DraftComment extends LineComment {
  id: string
  /** What its lines said when it was written. */
  lines?: string
}

/** Which diff is on the screen. */
export interface ReadDiff {
  head_sha: string
  version?: string | null
}

/** A text that is there already, being changed. */
export interface Edit {
  /** What it said when it was opened. */
  from: string
  text: string
  /** There was a text once: `from` can be empty by now. */
  isRewrite?: boolean
}

/** What somebody has written on one item and not sent. */
export interface ReviewDrafts {
  comments: DraftComment[]
  /** The comment being written; it stands on a line like the others. */
  writing?: Omit<DraftComment, 'id'>
  /** Answers being written, by the id of their thread. */
  answers: Record<string, string>
  /** By the id of the comment, or a name from `edits.ts`. */
  edits?: Record<string, Edit>
  /**
   * What stood in a box before a text was written into it, by the name of the
   * box: that of its answer, `ON_LINE`, or `ofEdit`. It goes when the text is
   * sent or thrown away; an empty box can still have its text back.
   */
  written?: Record<string, History>
}

/** The comment being written on a line. */
export const ON_LINE = ':line'
/** A thread and its first comment can have the same id. */
export const ofEdit = (name: string) => `:edit ${name}`

export const NO_DRAFTS: ReviewDrafts = { comments: [], answers: {} }

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isEdit = (value: unknown): value is Edit =>
  isObject(value) &&
  typeof value.from === 'string' &&
  typeof value.text === 'string'

const isHistory = (value: unknown): value is History =>
  isObject(value) &&
  (value.written === null ||
    (isObject(value.written) &&
      typeof value.written.text === 'string' &&
      typeof value.written.model === 'string')) &&
  Array.isArray(value.earlier) &&
  value.earlier.every(
    (one) =>
      isObject(one) &&
      typeof one.text === 'string' &&
      typeof one.own === 'boolean',
  )

const isComment = (value: unknown): value is LineComment =>
  isObject(value) &&
  typeof value.body === 'string' &&
  isObject(value.on) &&
  typeof value.on.path === 'string' &&
  typeof value.on.head_sha === 'string'

function parse(value: Record<string, unknown>): Record<string, ReviewDrafts> {
  return Object.fromEntries(
    Object.entries(value).flatMap(([key, drafts]) => {
      if (!isObject(drafts)) return []
      const { comments, writing, answers } = drafts
      const edits = Object.entries(
        isObject(drafts.edits) ? drafts.edits : {},
      ).filter((entry): entry is [string, Edit] => isEdit(entry[1]))
      const written = Object.entries(
        isObject(drafts.written) ? drafts.written : {},
      ).filter((entry): entry is [string, History] => isHistory(entry[1]))
      const kept: ReviewDrafts = {
        comments: (Array.isArray(comments) ? comments : []).filter(
          (one): one is DraftComment =>
            isComment(one) && 'id' in one && typeof one.id === 'string',
        ),
        ...(isComment(writing) ? { writing } : {}),
        answers: isObject(answers)
          ? Object.fromEntries(
              Object.entries(answers).filter(
                (entry): entry is [string, string] =>
                  typeof entry[1] === 'string' && entry[1] !== '',
              ),
            )
          : {},
        ...(edits.length > 0 ? { edits: Object.fromEntries(edits) } : {}),
        ...(written.length > 0 ? { written: Object.fromEntries(written) } : {}),
      }
      const empty =
        kept.comments.length === 0 &&
        !kept.writing &&
        !kept.edits &&
        !kept.written &&
        Object.keys(kept.answers).length === 0
      return empty ? [] : [[key, kept]]
    }),
  )
}

/** One entry for each item, so that a reload or a push loses nothing. */
const store = createPrefStore<Record<string, ReviewDrafts>>({
  key: 'iii::items-review-drafts',
  event: 'iii:items-review-drafts',
  defaults: {},
  parse,
})

export const draftsKey = (worker: string, id: string) => `${worker} ${id}`

/**
 * Where an item's drafts and writes are kept. By its `ref` where it has one:
 * an issue that is moved gets another `id`, and nothing begun on it is lost.
 */
export const keyOf = (worker: string, { id, host, ref }: Item): string =>
  draftsKey(worker, ref ? `${host} ${ref}` : id)

export function readDrafts(key: string): ReviewDrafts {
  return store.read()[key] ?? NO_DRAFTS
}

// React Compiler knows a hook by its name; `store.use()` would stand still.
const useStored = store.use

export function useDrafts(key: string): ReviewDrafts {
  return useStored()[0][key] ?? NO_DRAFTS
}

/** The text of this box is sent or thrown away, and what stood there with it. */
export function withoutHistory(
  { written, ...drafts }: ReviewDrafts,
  name: string,
): ReviewDrafts {
  const { [name]: _, ...others } = written ?? {}
  return Object.keys(others).length > 0
    ? { ...drafts, written: others }
    : drafts
}

/** Reads afresh, so that what another tab or a running send did stays. */
export function changeDrafts(
  key: string,
  change: (drafts: ReviewDrafts) => ReviewDrafts,
): void {
  store.write({ [key]: change(readDrafts(key)) })
}

export function setHistory(key: string, name: string, history: History): void {
  changeDrafts(key, (drafts) => {
    const others = withoutHistory(drafts, name)
    return !history.written && history.earlier.length === 0
      ? others
      : { ...others, written: { ...others.written, [name]: history } }
  })
}

export const historyIn = ({ written }: ReviewDrafts, name: string): History =>
  written?.[name] ?? NO_HISTORY

/** Moves the comment being written to those that wait for the review. */
export function keepComment(key: string): void {
  changeDrafts(key, ({ writing, ...drafts }) => {
    const body = writing?.body.trim()
    if (!writing || !body) return drafts
    const comment = { ...writing, id: crypto.randomUUID(), body }
    return withoutHistory(
      { ...drafts, comments: [...drafts.comments, comment] },
      ON_LINE,
    )
  })
}

export function dropComments(key: string, ids: readonly string[]): void {
  changeDrafts(key, (drafts) => ({
    ...drafts,
    comments: drafts.comments.filter(({ id }) => !ids.includes(id)),
  }))
}

/** Puts one on the diff that is on the screen now. */
export function moveComment(key: string, id: string, on: OnLines): void {
  changeDrafts(key, (drafts) => ({
    ...drafts,
    comments: drafts.comments.map((one) =>
      one.id === id ? { ...one, on } : one,
    ),
  }))
}

/** Written on another diff than this one: a service refuses it. */
export const isOld = (on: OnLines, read: ReadDiff): boolean =>
  on.head_sha !== read.head_sha ||
  (!!on.version && !!read.version && on.version !== read.version)

/**
 * The comments that can be sent for a diff, and those that stay: with an old
 * one among them, a service refuses the whole review.
 */
export function forDiff(
  comments: readonly DraftComment[],
  read: ReadDiff,
): { ready: DraftComment[]; old: DraftComment[] } {
  return {
    ready: comments.filter(({ on }) => !isOld(on, read)),
    old: comments.filter(({ on }) => isOld(on, read)),
  }
}

export function setAnswer(key: string, thread: string, body: string): void {
  changeDrafts(key, (drafts) => ({
    ...drafts,
    answers: { ...drafts.answers, [thread]: body },
  }))
}

/** Throws away what was begun. */
export function dropAnswer(key: string, name: string): void {
  changeDrafts(key, (drafts) => {
    const { [name]: _, ...answers } = drafts.answers
    return withoutHistory({ ...drafts, answers }, name)
  })
}

/** Begins a comment on lines, or throws the one that was begun away. */
export function setWriting(
  key: string,
  next: ReviewDrafts['writing'] | null,
): void {
  changeDrafts(key, ({ writing: _, ...drafts }) =>
    withoutHistory(next ? { ...drafts, writing: next } : drafts, ON_LINE),
  )
}
