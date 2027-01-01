import type { FileDiffMetadata } from '@pierre/diffs'
import { useState } from 'react'
import type { ChangedFile, Talk } from '../../types'
import type { CodeItem } from './code-context'
import { type Folds, isFolded } from './folds'
import { createKeeper } from './keep'
import { parsePatch, whyNoPatch } from './patch'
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
  folds,
  hideWhitespace,
  isViewed,
}: {
  files: readonly ChangedFile[]
  /** Those asked for by name, with their patch. */
  large: ReadonlyMap<string, Large>
  threads: readonly Talk[]
  folds: Folds
  hideWhitespace: boolean
  isViewed: (file: ChangedFile) => boolean
}): {
  items: CodeItem[]
  lost: Talk[]
} {
  const [keepDiff] = useState(() => createKeeper<FileDiffMetadata>())
  const [keepItem] = useState(() => createKeeper<CodeItem>())
  const byPath = threadsByPath(files, threads)
  const lost = threads.filter(
    ({ on }) =>
      !on ||
      !files.some(({ path, was }) => on.path === path || on.path === was),
  )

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
    const placed = placeNotes(diff, byPath.get(path) ?? [])
    lost.push(...placed.lost)

    const why =
      whole?.failed ??
      whyNoPatch(file) ??
      (diff.hunks.length > 0
        ? null
        : hideWhitespace && parsed(false).hunks.length > 0
          ? 'Only whitespace has changed.'
          : 'This change can’t be shown here.')
    const loading = whole?.loading ?? false
    const collapsed = isFolded(folds, listed, isViewed(listed))
    const { notes } = placed
    return keepItem(
      path,
      [
        listed,
        diff,
        why,
        loading,
        collapsed,
        ...notes.flatMap(({ side, lineNumber, metadata }) => [
          side,
          lineNumber,
          ...metadata.threads,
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
                metadata: { threads: [], why },
              },
              ...notes,
            ]
          : notes,
        collapsed,
        version,
        file,
        loading,
      }),
    )
  })
  // The viewer looks at the list itself first.
  const [keepList] = useState(() => createKeeper<CodeItem[]>())
  return {
    items: keepList('', items, () => items),
    lost,
  }
}
