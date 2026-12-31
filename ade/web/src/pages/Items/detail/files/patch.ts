// From T3 Code (MIT), see ade/NOTICE.
import { withoutWhitespace } from '@iii-workers/editor-prefs'
import { type FileDiffMetadata, processFile } from '@pierre/diffs'
import { diffArrays } from 'diff'
import type { ChangedFile } from '../../types'

/** Above this a file starts folded: nobody waits for one they won't read. */
export const MANY_LINES = 1500
/** Longer runs of changed lines keep their whitespace changes. */
const MAX_EDITS = 1000

const TYPES = {
  added: 'new',
  removed: 'deleted',
  modified: 'change',
  changed: 'change',
  copied: 'change',
} as const

let made = 0

/** What the diff library shows. A file without a patch has no hunks. */
export function parsePatch(
  file: ChangedFile,
  ignoreWhitespace = false,
): FileDiffMetadata {
  const text = file.patch ?? ''
  // A service sends the hunks alone or with git's lines above them.
  const start = text.startsWith('@@ ') ? 0 : text.indexOf('\n@@ ') + 1
  const hunks = text.startsWith('@@ ', start) ? text.slice(start) : ''
  // Without its line end the last line would run into the next one.
  const whole = hunks === '' || hunks.endsWith('\n') ? hunks : `${hunks}\n`
  const diff = processFile(
    `--- a\n+++ a\n${ignoreWhitespace ? withoutWhitespaceChanges(whole) : whole}`,
    { isGitDiff: false },
  )
  if (!diff) throw new Error(`No diff for ${file.path}`)
  // Without a key of its own a diff goes by its name in the library, and what
  // was drawn for the file stays: with other whitespace, or after a push.
  diff.cacheKey = `${++made} ${file.path}`
  // Names go around the patch: in it, a tab or an umlaut becomes another.
  diff.name = file.path
  diff.prevName = file.was && file.was !== file.path ? file.was : undefined
  diff.type =
    file.status === 'renamed'
      ? diff.hunks.length > 0
        ? 'rename-changed'
        : 'rename-pure'
      : TYPES[file.status]
  return diff
}

/**
 * The hunks as `git diff -w` would show them. A pair that differs in
 * whitespace only becomes an unchanged line, which counts for both sides as
 * the pair did, so the numbers in the hunk headers stay true.
 */
function withoutWhitespaceChanges(hunks: string): string {
  const out: string[] = []
  let hunk: string[] = []
  let removed: string[] = []
  let added: string[] = []
  const endRun = () => {
    const parts =
      removed.length > 0 && added.length > 0
        ? diffArrays(removed, added, {
            comparator: (a, b) =>
              withoutWhitespace(a.slice(1)) === withoutWhitespace(b.slice(1)),
            maxEditLength: MAX_EDITS,
          })
        : undefined
    if (!parts) hunk.push(...removed, ...added)
    // Unchanged lines are the new file's.
    else
      for (const part of parts)
        hunk.push(
          ...(part.added || part.removed
            ? part.value
            : part.value.map((line) => ` ${line.slice(1)}`)),
        )
    removed = []
    added = []
  }
  const endHunk = () => {
    endRun()
    if (hunk.some((line) => line[0] === '+' || line[0] === '-'))
      out.push(...hunk)
    hunk = []
  }
  for (const line of hunks.split('\n')) {
    if (line.startsWith('@@ ')) {
      endHunk()
      hunk.push(line)
    } else if (line[0] === '-') {
      if (added.length > 0) endRun()
      removed.push(line)
    } else if (line[0] === '+') added.push(line)
    // The note on a missing last line end: gone, whitespace is all it says.
    else if (line[0] !== '\\') {
      endRun()
      hunk.push(line)
    }
  }
  endHunk()
  return out.join('\n')
}

const PICTURE = /\.(avif|bmp|gif|heic|ico|jpe?g|png|svg|tiff?|webp)$/i

/** Why there is nothing to read, in a sentence; `null` when there is. */
export function whyNoPatch(file: ChangedFile): string | null {
  if (file.no_patch === 'too_big')
    return 'This change is too large to come with the others.'
  if (file.patch) return null
  const { additions, deletions } = file
  const isKnown = additions != null && deletions != null
  const counted = isKnown && additions + deletions > 0
  if (PICTURE.test(file.path) && !counted)
    return 'A picture. It can be seen on the service.'
  if (file.status === 'renamed' || file.status === 'copied') {
    const moved = file.status === 'renamed' ? 'Moved' : 'Copied'
    if (isKnown && !counted)
      return file.was
        ? `${moved} from ${file.was}. Nothing in it has changed.`
        : `${moved}. Nothing in it has changed.`
  }
  if (!isKnown)
    return 'The service doesn’t show this change: it is too large, or it is not text.'
  if (counted) return 'This change is too large for the service to show.'
  if (file.status === 'added') return 'A new file that is empty or not text.'
  if (file.status === 'removed')
    return 'A deleted file that was empty or not text.'
  return 'No line has changed: its mode has, or it is not text.'
}
