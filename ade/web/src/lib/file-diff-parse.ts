import { withoutWhitespace } from '@iii-workers/editor-prefs'
import { type FileDiffMetadata, processFile } from '@pierre/diffs'
import { createTwoFilesPatch, diffArrays } from 'diff'

/**
 * How many added and removed lines the full diff may need. Its time grows
 * with the square of that number: 1,000 take a twentieth of a second, a
 * rewritten file of 20,000 lines stood still for minutes.
 */
const MAX_EDITS = 1000
/**
 * For the second try, on the lines that both sides have: about a second. A
 * number and no time, so that two files have the same diff on every machine.
 */
const MAX_SHARED_EDITS = 3000
/**
 * Marking words takes as long as the two lines, squared: a hundred million
 * is half a second at worst, and some 6,000 changed lines of code. Two
 * hundred lines of 1,000 characters took six seconds.
 */
const MAX_WORD_COST = 100_000_000
/** Pierre marks no words in a longer line, and gives it no code colours. */
const MAX_WORD_LINE = 1000
/**
 * Code colours, too, take as long as a line squared, and the whole file gets
 * them: 400 lines of 990 characters took eight seconds. This is half of one.
 */
const MAX_COLOR_COST = 25_000_000
/** The longest line that gets colours in a file above that. */
const MAX_COLOR_LINE = 200
const CONTEXT = 4

export interface DiffFile {
  name: string
  contents: string
}

export interface ParsedFileDiff {
  fileDiff: FileDiffMetadata
  /**
   * `words`: too much changed to mark the words in it. `lines`: too different
   * to match lines, so the changed part is one piece, removed and then added.
   */
  simplified: 'words' | 'lines' | null
  /** Quick enough to compare in full again and again, as an editor does. */
  quick: boolean
  /** The longest line that gets code colours; unset, it is Pierre's limit. */
  tokenizeMaxLineLength?: number
  /** Whitespace changes the diff leaves out: these only, or these as well. */
  hidden: 'all' | 'some' | null
}

/**
 * Pierre's `parseDiffFromFile`, with an end to how long it may take, and with
 * git's meaning of whitespace: Pierre only looks past it around a line.
 */
export function parseFileDiff(
  oldFile: DiffFile,
  newFile: DiffFile,
  ignoreWhitespace: boolean,
): ParsedFileDiff {
  // The patch only says whether the names differ: written into it, a tab or
  // an umlaut in a name comes back as something else.
  const renamed = oldFile.name !== newFile.name
  const { patch, matched, quick, hidden } =
    (ignoreWhitespace ? null : exactPatch(oldFile, newFile, renamed)) ??
    patchByKeys(
      oldFile.contents,
      newFile.contents,
      ignoreWhitespace ? withoutWhitespace : (line) => line,
      renamed,
    )
  const fileDiff = processFile(patch, { oldFile, newFile, throwOnError: true })
  if (!fileDiff) throw new Error(`No diff for ${newFile.name}`)
  fileDiff.name = newFile.name
  if (renamed) fileDiff.prevName = oldFile.name
  // A key of the file names would make two versions of a file one diff.
  fileDiff.cacheKey = undefined
  return {
    fileDiff,
    simplified: !matched
      ? 'lines'
      : wordCost(fileDiff) > MAX_WORD_COST
        ? 'words'
        : null,
    quick,
    tokenizeMaxLineLength:
      colorCost(fileDiff) > MAX_COLOR_COST ? MAX_COLOR_LINE : undefined,
    hidden: !hidden ? null : fileDiff.hunks.length ? 'some' : 'all',
  }
}

interface Patch {
  patch: string
  /** False if it was too much to match the lines. */
  matched: boolean
  quick: boolean
  /** Whether lines count as the same that are not. */
  hidden: boolean
}

function exactPatch(
  oldFile: DiffFile,
  newFile: DiffFile,
  renamed: boolean,
): Patch | null {
  const patch = createTwoFilesPatch(
    'a',
    renamed ? 'b' : 'a',
    oldFile.contents,
    newFile.contents,
    undefined,
    undefined,
    { maxEditLength: MAX_EDITS },
  )
  return patch ? { patch, matched: true, quick: true, hidden: false } : null
}

/** As long as Pierre takes a line to be: without its line end. */
const lengthOf = (line: string): number =>
  line.length - (line.endsWith('\r\n') ? 2 : line.endsWith('\n') ? 1 : 0)

/** What marking the changed words would take: each removed line is compared
 * with the added line beside it. */
function wordCost({
  hunks,
  deletionLines,
  additionLines,
}: FileDiffMetadata): number {
  let cost = 0
  for (const { hunkContent } of hunks)
    for (const part of hunkContent) {
      if (part.type !== 'change') continue
      const pairs = Math.min(part.deletions, part.additions)
      for (let i = 0; i < pairs; i++) {
        const before = lengthOf(deletionLines[part.deletionLineIndex + i])
        const after = lengthOf(additionLines[part.additionLineIndex + i])
        if (before <= MAX_WORD_LINE && after <= MAX_WORD_LINE)
          // And a little for each line, however short.
          cost += (before + after) ** 2 + 10_000
      }
    }
  return cost
}

function colorCost(fileDiff: FileDiffMetadata): number {
  let cost = 0
  for (const side of [fileDiff.deletionLines, fileDiff.additionLines])
    for (const line of side) {
      const length = lengthOf(line)
      if (length > MAX_COLOR_LINE && length <= MAX_WORD_LINE)
        cost += length ** 2
    }
  return cost
}

/** Lines with their line ends, as the line diff compares them. */
function linesOf(text: string): string[] {
  return text.match(/[^\n]*\n|[^\n]+$/g) ?? []
}

/** The patch of two texts whose lines are the same where their keys are. */
export function patchByKeys(
  oldText: string,
  newText: string,
  key: (line: string) => string,
  renamed: boolean,
): Patch {
  const oldLines = linesOf(oldText)
  const newLines = linesOf(newText)
  const oldKeys = oldLines.map(key)
  const newKeys = newLines.map(key)
  const matches = matchLines(oldKeys, newKeys)
  const pairs = matches ?? sameEnds(oldKeys, newKeys)
  const edits = oldLines.length + newLines.length - 2 * pairs.length
  return {
    patch: patchFromPairs(oldLines, newLines, pairs, renamed),
    matched: matches !== null,
    quick: matches !== null && edits <= MAX_EDITS,
    hidden: pairs.some(([o, n]) => oldLines[o] !== newLines[n]),
  }
}

type Pair = [oldIndex: number, newIndex: number]

/**
 * A line that only one side has can't match anything. Without those lines a
 * rewritten or re-indented file is quick to compare, and with them put back
 * the rows are the same. That comes from T3 Code (see `ade/NOTICE`).
 */
function matchLines(oldKeys: string[], newKeys: string[]): Pair[] | null {
  const inOld = new Set(oldKeys)
  const inNew = new Set(newKeys)
  const oldShared = [...oldKeys.keys()].filter((i) => inNew.has(oldKeys[i]))
  const newShared = [...newKeys.keys()].filter((i) => inOld.has(newKeys[i]))
  const parts = diffArrays(
    oldShared.map((i) => oldKeys[i]),
    newShared.map((i) => newKeys[i]),
    { maxEditLength: MAX_SHARED_EDITS },
  )
  if (!parts) return null
  const pairs: Pair[] = []
  let oldAt = 0
  let newAt = 0
  for (const { added, removed, count } of parts) {
    if (!added && !removed)
      for (let i = 0; i < count; i++)
        pairs.push([oldShared[oldAt + i], newShared[newAt + i]])
    if (!added) oldAt += count
    if (!removed) newAt += count
  }
  return pairs
}

/** For what is still too much, like a file sorted anew: one change, from the
 * first difference to the last. */
function sameEnds(oldKeys: string[], newKeys: string[]): Pair[] {
  const pairs: Pair[] = []
  const shorter = Math.min(oldKeys.length, newKeys.length)
  let head = 0
  while (head < shorter && oldKeys[head] === newKeys[head]) {
    pairs.push([head, head])
    head++
  }
  let tail = 0
  while (
    tail < shorter - head &&
    oldKeys.at(-1 - tail) === newKeys.at(-1 - tail)
  )
    tail++
  for (let i = tail; i > 0; i--)
    pairs.push([oldKeys.length - i, newKeys.length - i])
  return pairs
}

/** A unified patch from the lines both sides share, in order. */
function patchFromPairs(
  oldLines: string[],
  newLines: string[],
  pairs: Pair[],
  renamed: boolean,
): string {
  const out = ['--- a\n', renamed ? '+++ b\n' : '+++ a\n']
  const push = (sign: string, line: string) => {
    out.push(sign, line)
    if (!line.endsWith('\n')) out.push('\n\\ No newline at end of file\n')
  }
  // The changes: the gaps between two shared lines.
  const gaps: [
    oldFrom: number,
    oldTo: number,
    newFrom: number,
    newTo: number,
  ][] = []
  let oldAt = 0
  let newAt = 0
  for (const [o, n] of [...pairs, [oldLines.length, newLines.length]]) {
    if (o > oldAt || n > newAt) gaps.push([oldAt, o, newAt, n])
    oldAt = o + 1
    newAt = n + 1
  }
  for (let first = 0; first < gaps.length; ) {
    let last = first
    while (
      last + 1 < gaps.length &&
      gaps[last + 1][0] - gaps[last][1] <= 2 * CONTEXT
    )
      last++
    const before = Math.min(CONTEXT, gaps[first][0], gaps[first][2])
    const oldStart = gaps[first][0] - before
    const newStart = gaps[first][2] - before
    const after = Math.min(CONTEXT, oldLines.length - gaps[last][1])
    const oldCount = gaps[last][1] + after - oldStart
    const newCount = gaps[last][3] + after - newStart
    // An empty side names the line before it.
    out.push(
      `@@ -${oldStart + (oldCount ? 1 : 0)},${oldCount} +${newStart + (newCount ? 1 : 0)},${newCount} @@\n`,
    )
    // Unchanged lines are the new file's, as in the library's own patch.
    let context = newStart
    for (const [oldFrom, oldTo, newFrom, newTo] of gaps.slice(
      first,
      last + 1,
    )) {
      for (; context < newFrom; context++) push(' ', newLines[context])
      for (let i = oldFrom; i < oldTo; i++) push('-', oldLines[i])
      for (let i = newFrom; i < newTo; i++) push('+', newLines[i])
      context = newTo
    }
    for (let i = 0; i < after; i++) push(' ', newLines[context + i])
    first = last + 1
  }
  return out.join('')
}
