/**
 * Browsing folders by typing a path: what is shown, and what Tab completes.
 *
 * Taken from T3 Code (packages/client-runtime/src/state/filesystem.ts and
 * packages/shared/src/searchRanking.ts at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: only the ranking the folders need, and the browser says where a character
 * ends.
 */
import {
  canNavigateUp,
  collapsePosixRoot,
  foldSearchText,
  getBrowseDirectoryPath,
  getBrowseLeafPathSegment,
  getBrowseParentPath,
  hasTrailingPathSeparator,
  isFilesystemBrowseQuery,
} from './paths'

export interface FilesystemBrowseEntry {
  readonly name: string
  readonly fullPath: string
}

export function getFilesystemBrowsePath(
  query: string,
  platform = '',
  enabled = true,
) {
  const isBrowsing = enabled && isFilesystemBrowseQuery(query, platform)
  // A bare drive has no separator, so it would otherwise filter its own listing by "D:".
  const browseQuery = /^[a-zA-Z]:$/.test(query)
    ? `${query}\\`
    : collapsePosixRoot(query, platform)
  const directoryPath = isBrowsing ? getBrowseDirectoryPath(browseQuery) : ''
  const filterQuery =
    isBrowsing && !hasTrailingPathSeparator(browseQuery)
      ? getBrowseLeafPathSegment(browseQuery)
      : ''
  const parentPath = isBrowsing ? getBrowseParentPath(directoryPath) : null

  return {
    isBrowsing,
    directoryPath,
    filterQuery,
    parentPath,
    canBrowseUp: isBrowsing && canNavigateUp(directoryPath),
  }
}

function scoreSubsequenceMatch(value: string, query: string): number | null {
  let searchFrom = 0
  let first = -1
  let previous = -1
  let gapPenalty = 0
  for (const character of query) {
    const at = value.indexOf(character, searchFrom)
    if (at === -1) return null
    if (first === -1) first = at
    if (previous !== -1) gapPenalty += at - previous - 1
    previous = at + character.length - 1
    searchFrom = previous + 1
  }
  const spanPenalty = previous - first + 1 - query.length
  return first * 2 + gapPenalty * 3 + spanPenalty + lengthPenalty(value, query)
}

function lengthPenalty(value: string, query: string): number {
  return Math.min(64, Math.max(0, value.length - query.length))
}

const BROWSE_BOUNDARY_MARKERS = [' ', '-', '_', '.']

function findBoundaryMatchIndex(value: string, query: string, from: number) {
  for (let at = from; at !== -1; at = value.indexOf(query, at + 1)) {
    if (at > 0 && BROWSE_BOUNDARY_MARKERS.includes(value[at - 1])) return at
  }
  return null
}

/**
 * Lower is better: the name itself, one that starts so, a word that does, one
 * that holds it, its letters in order. Position penalties stay under 1000 for
 * 255-character names, so the tiers never overlap.
 */
function scoreQueryMatch(value: string, query: string): number | null {
  if (!value || !query) return null
  if (value === query) return 0
  const penalty = lengthPenalty(value, query)
  if (value.startsWith(query)) return 1000 + penalty
  const includesIndex = value.indexOf(query)
  if (includesIndex !== -1) {
    const boundaryIndex = findBoundaryMatchIndex(value, query, includesIndex)
    if (boundaryIndex !== null) return 2000 + boundaryIndex * 2 + penalty
    return 3000 + includesIndex * 2 + penalty
  }
  const fuzzyScore = scoreSubsequenceMatch(value, query)
  return fuzzyScore === null ? null : 4000 + fuzzyScore
}

export function filterFilesystemBrowseEntries(
  entries: readonly FilesystemBrowseEntry[],
  query: string,
): {
  visibleEntries: readonly FilesystemBrowseEntry[]
  exactEntry: FilesystemBrowseEntry | null
} {
  // macOS Finder stores names decomposed (NFD), while typed text is composed (NFC).
  const normalizedQuery = query.normalize('NFC')
  const lowerQuery = query.toLowerCase()
  const foldedQuery = foldSearchText(query)
  const showHidden = query.startsWith('.')
  const candidates = entries.filter(
    (entry) => showHidden || !entry.name.startsWith('.'),
  )
  const matches: Array<{ entry: FilesystemBrowseEntry; score: number }> = []
  if (lowerQuery.length > 0) {
    for (const entry of candidates) {
      const lowerName = entry.name.toLowerCase()
      const rawScore = scoreQueryMatch(lowerName, lowerQuery)
      const foldedScore = scoreQueryMatch(
        foldSearchText(entry.name),
        foldedQuery,
      )
      const best =
        rawScore === null
          ? foldedScore
          : foldedScore === null
            ? rawScore
            : Math.min(rawScore, foldedScore)
      if (best !== null) matches.push({ entry, score: best })
    }
  }
  const visibleEntries =
    lowerQuery.length === 0
      ? candidates
      : matches
          .sort((left, right) => left.score - right.score)
          .map((match) => match.entry)
  const normalizedMatches = visibleEntries.filter(
    (entry) => entry.name.normalize('NFC') === normalizedQuery,
  )
  const exactEntry =
    query.length > 0
      ? (visibleEntries.find((entry) => entry.name === query) ??
        (normalizedMatches.length === 1 ? normalizedMatches[0] : null))
      : null

  return { visibleEntries, exactEntry }
}

/** Shell-style Tab: a single match enters the directory, several extend to their common prefix. */
export function getFilesystemBrowseTabCompletion(
  visibleEntries: readonly FilesystemBrowseEntry[],
  filterQuery: string,
): { readonly name: string; readonly isComplete: boolean } | null {
  const lowerQuery = filterQuery.toLowerCase()
  const lowerNormalizedQuery = filterQuery.normalize('NFC').toLowerCase()
  const foldedQuery = foldSearchText(filterQuery)
  const startsAsTyped = (entry: FilesystemBrowseEntry) =>
    entry.name.normalize('NFC').toLowerCase().startsWith(lowerNormalizedQuery)
  // Names spelled as typed win. Compared in NFC, so a decomposed "é" does not count as a typed "e".
  const foldAccents = !visibleEntries.some(startsAsTyped)
  const prefixEntries = visibleEntries.filter(
    (entry) =>
      startsAsTyped(entry) ||
      entry.name.toLowerCase().startsWith(lowerQuery) ||
      (foldAccents && foldSearchText(entry.name).startsWith(foldedQuery)),
  )
  const [first, ...rest] = prefixEntries
  if (first === undefined) return null
  if (rest.length === 0) return { name: first.name, isComplete: true }
  const extendsFolded = (name: string) => {
    const foldedName = foldSearchText(name)
    return (
      foldAccents &&
      foldedName.length > foldedQuery.length &&
      foldedName.startsWith(foldedQuery)
    )
  }
  const rawName = sharedNamePrefix(prefixEntries, lowerQuery, (name) => name)
  if (rawName !== null) {
    const lowerNormalizedRawName = rawName.normalize('NFC').toLowerCase()
    if (
      rawName.toLowerCase().startsWith(lowerQuery) ||
      (lowerNormalizedRawName.length > lowerNormalizedQuery.length &&
        lowerNormalizedRawName.startsWith(lowerNormalizedQuery)) ||
      extendsFolded(rawName)
    )
      return { name: rawName, isComplete: false }
  }
  // A shared accented prefix spelled decomposed (macOS) and composed has no raw match;
  // compare composed forms, which must still extend the composed query.
  const composedName = sharedNamePrefix(
    prefixEntries,
    lowerNormalizedQuery,
    (name) => name.normalize('NFC'),
  )
  return composedName !== null &&
    (composedName.toLowerCase().startsWith(lowerNormalizedQuery) ||
      extendsFolded(composedName))
    ? { name: composedName, isComplete: false }
    : null
}

/** Moves a cut in `text` back so that it does not split what is read as one character. */
function characterCut(text: string, end: number): number {
  let cut = 0
  for (const { index, segment } of new Intl.Segmenter().segment(text)) {
    if (index + segment.length > end) break
    cut = index + segment.length
  }
  return cut
}

function sharedNamePrefix(
  entries: readonly FilesystemBrowseEntry[],
  lowerQuery: string,
  spell: (name: string) => string,
): string | null {
  const names = entries.map((entry) => spell(entry.name))
  const [first] = names
  if (first === undefined) return null
  let length = first.length
  for (const name of names) {
    let common = 0
    while (
      common < length &&
      first[common]?.toLowerCase() === name[common]?.toLowerCase()
    )
      common += 1
    length = common
  }
  for (const name of names)
    length = Math.min(length, characterCut(name, length))
  const name = first.slice(0, length)
  const lowerName = name.toLowerCase()
  return lowerName.length > lowerQuery.length &&
    names.every((other) => other.toLowerCase().startsWith(lowerName))
    ? name
    : null
}

export function createBrowseNavigationCoordinator() {
  let generation = 0

  return {
    invalidate: () => {
      generation += 1
    },
    run: async (load: () => Promise<void>, commit: () => void) => {
      const navigationGeneration = ++generation
      await load()
      if (navigationGeneration !== generation) return false
      commit()
      return true
    },
  }
}
