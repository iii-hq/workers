import type { FileDiffMetadata } from '@pierre/diffs'
import { useState } from 'react'
import type { ChangedFile, OnLines, Talk } from '../../types'
import type { CodeItem } from './code-context'
import { type Folds, isFolded } from './folds'
import { createKeeper } from './keep'
import { placeAgain } from './lines'
import { parsePatch, whyNoPatch } from './patch'
import { isOld, type ReadDiff, type ReviewDrafts } from './review-drafts'
import { placeNotes, threadsByPath } from './threads'

interface Large {
  file?: ChangedFile
  failed: string | null
  loading: boolean
}

/** The files as the viewer wants them; one that is the same stays the same. */
export function useCodeItems({
  files,
  large,
  threads,
  drafts,
  read,
  folds,
  hideWhitespace,
  startsFolded,
  isViewed,
  hasChanged,
}: {
  files: readonly ChangedFile[]
  /** Those asked for by name, with their patch. */
  large: ReadonlyMap<string, Large>
  threads: readonly Talk[]
  drafts: ReviewDrafts
  read: ReadDiff
  folds: Folds
  hideWhitespace: boolean
  startsFolded: boolean
  isViewed: (file: ChangedFile) => boolean
  hasChanged: (file: ChangedFile) => boolean
}): {
  items: CodeItem[]
  lost: Talk[]
  writingIsLost: boolean
  /** Where comments on an earlier commit can go now, by their id. */
  again: Map<string, OnLines>
} {
  const [keepDiff] = useState(() => createKeeper<FileDiffMetadata>())
  const [keepItem] = useState(() => createKeeper<CodeItem>())
  const [keepPlace] = useState(() => createKeeper<OnLines | null>())
  const again = new Map<string, OnLines>()
  const byPath = threadsByPath(files, threads)
  const lost = threads.filter(
    ({ on }) =>
      !on ||
      !files.some(({ path, was }) => on.path === path || on.path === was),
  )
  let writingIsLost = drafts.writing !== undefined

  const items = files.map((listed) => {
    const { path } = listed
    const whole = large.get(path)
    const file = whole?.file
      ? { ...listed, patch: whole.file.patch, no_patch: whole.file.no_patch }
      : listed
    const parsed = (quiet: boolean) =>
      keepDiff(
        `${quiet ? 'quiet' : 'whole'} ${path}`,
        [file.patch, file.status, file.was],
        () => parsePatch(file, quiet),
      )
    const diff = parsed(hideWhitespace)
    const placed = placeNotes(file, diff, byPath.get(path) ?? [], drafts)
    lost.push(...placed.lost)
    for (const draft of drafts.comments) {
      if (draft.on.path !== path || !isOld(draft.on, read)) continue
      const on = keepPlace(
        draft.id,
        [draft, file.patch, read.head_sha, read.version],
        () => placeAgain(file, draft, read),
      )
      if (on) again.set(draft.id, on)
    }

    const why =
      whole?.failed ??
      whyNoPatch(file) ??
      (diff.hunks.length > 0
        ? null
        : hideWhitespace && parsed(false).hunks.length > 0
          ? 'Only whitespace has changed.'
          : 'This change can’t be shown here.')
    const viewed = isViewed(listed)
    const changed = hasChanged(listed)
    const loading = whole?.loading ?? false
    const collapsed = isFolded(folds, listed, viewed, startsFolded)
    const { notes } = placed
    // A folded file would hide what is being written.
    if (!collapsed && notes.some(({ metadata }) => metadata.writing))
      writingIsLost = false
    return keepItem(
      path,
      [
        listed,
        diff,
        why,
        viewed,
        changed,
        loading,
        collapsed,
        ...notes.flatMap(({ side, lineNumber, metadata }) => [
          side,
          lineNumber,
          metadata.writing?.path,
          ...metadata.threads,
          ...metadata.drafts,
        ]),
      ],
      (version): CodeItem => ({
        id: path,
        type: 'diff',
        fileDiff: diff,
        // Line 0 stands above the lines, also when there are none. A deleted
        // file has nothing on the new side, not even this.
        annotations: why
          ? [
              {
                side: file.status === 'removed' ? 'deletions' : 'additions',
                lineNumber: 0,
                metadata: { threads: [], drafts: [], why },
              },
              ...notes,
            ]
          : notes,
        collapsed,
        version,
        file,
        viewed,
        changed,
        loading,
      }),
    )
  })
  // The viewer looks at the list itself first.
  const [keepList] = useState(() => createKeeper<CodeItem[]>())
  return {
    items: keepList('', items, () => items),
    lost,
    writingIsLost,
    again,
  }
}
