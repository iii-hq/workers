// From T3 Code (MIT), see ade/NOTICE.
import { createPrefStore } from '@iii-workers/editor-prefs'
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
}

export const NO_DRAFTS: ReviewDrafts = { comments: [], answers: {} }

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isEdit = (value: unknown): value is Edit =>
  isObject(value) &&
  typeof value.from === 'string' &&
  typeof value.text === 'string'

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
      }
      const empty =
        kept.comments.length === 0 &&
        !kept.writing &&
        !kept.edits &&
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

/** Reads afresh, so that what another tab or a running send did stays. */
export function changeDrafts(
  key: string,
  change: (drafts: ReviewDrafts) => ReviewDrafts,
): void {
  store.write({ [key]: change(readDrafts(key)) })
}

/** Moves the comment being written to those that wait for the review. */
export function keepComment(key: string): void {
  changeDrafts(key, ({ writing, ...drafts }) => {
    const body = writing?.body.trim()
    if (!writing || !body) return drafts
    const comment = { ...writing, id: crypto.randomUUID(), body }
    return { ...drafts, comments: [...drafts.comments, comment] }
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
