// From T3 Code (MIT), see ade/NOTICE.
import type { DiffLineAnnotation, FileDiffMetadata } from '@pierre/diffs'
import type { ChangedFile, OnLines, Talk } from '../../types'
import { anchorOf, isInDiff } from './lines'
import type { DraftComment, ReviewDrafts } from './review-drafts'

/** What stands under one line of the diff. */
export interface Notes {
  threads: Talk[]
  drafts: DraftComment[]
  /** The comment being written goes here. */
  writing?: OnLines
  /** Line 0, above the lines: why there are none. */
  why?: string
}

/** The threads of each file under the name it has now. */
export function threadsByPath(
  files: readonly ChangedFile[],
  threads: readonly Talk[],
): Map<string, Talk[]> {
  const now = new Map(files.map((file) => [file.was ?? file.path, file.path]))
  for (const { path } of files) now.set(path, path)
  const byPath = new Map<string, Talk[]>()
  for (const thread of threads) {
    if (!thread.on) continue
    const path = now.get(thread.on.path) ?? thread.on.path
    byPath.set(path, [...(byPath.get(path) ?? []), thread])
  }
  return byPath
}

function lineIn(diff: FileDiffMetadata, on: OnLines | null | undefined) {
  const anchor = on && !on.outdated ? anchorOf(on) : null
  return anchor && isInDiff(diff, anchor) ? anchor : null
}

/** Everything under the lines of one file, and the threads without a line. */
export function placeNotes(
  file: ChangedFile,
  diff: FileDiffMetadata,
  threads: readonly Talk[],
  { comments, writing }: Pick<ReviewDrafts, 'comments' | 'writing'>,
): { notes: DiffLineAnnotation<Notes>[]; lost: Talk[] } {
  const byLine = new Map<string, DiffLineAnnotation<Notes>>()
  const at = (on: OnLines | null | undefined): Notes | null => {
    const anchor = lineIn(diff, on)
    if (!anchor) return null
    const key = `${anchor.side} ${anchor.line}`
    const there = byLine.get(key) ?? {
      side: anchor.side,
      lineNumber: anchor.line,
      metadata: { threads: [], drafts: [] },
    }
    byLine.set(key, there)
    return there.metadata
  }
  const lost = threads.filter((thread) => {
    const notes = at(thread.on)
    notes?.threads.push(thread)
    return !notes
  })
  for (const draft of comments)
    if (draft.on.path === file.path) at(draft.on)?.drafts.push(draft)
  if (writing?.on.path === file.path) {
    const notes = at(writing.on)
    if (notes) notes.writing = writing.on
  }
  return { notes: [...byLine.values()], lost }
}
