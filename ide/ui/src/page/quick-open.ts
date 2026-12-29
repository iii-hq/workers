/* Go to file (⌘P): the pure half. Which key opens it on each platform,
   how a typed query is prepared for the worker, and which characters of a
   path the worker's fuzzy scorer matched — so a row can show WHY it is
   there. React-free so the tests and the editor pane import it without
   the dialog. */

import type { PageShortcut } from '@iii-dev/console-ui'
import { relativeTo } from './coder'
import { basename, dirname } from './paths'

export type QuickOpenPlatform = 'mac' | 'other'

/** The chord the console's registry knows (palette rows, the shortcut
    sheet): `Ctrl+P` on a Mac and `Alt+P` elsewhere, because the registry
    keeps ⌘P for the browser's Print. The page itself also takes ⌘P while
    focus is inside it (`isQuickOpenKey`), the key every editor uses. */
export const QUICK_OPEN_SHORTCUT: PageShortcut = { mac: ['Ctrl+P'], other: ['Alt+P'] }

export function quickOpenPlatform(): QuickOpenPlatform {
  if (typeof navigator === 'undefined') return 'other'
  return /Mac|iPhone|iPad|iPod/.test(navigator.userAgent) ? 'mac' : 'other'
}

/** How the key prints in a hint, for the reader's platform. */
export function quickOpenKeyLabel(platform: QuickOpenPlatform): string {
  return platform === 'mac' ? '⌘P' : 'Alt+P'
}

export interface KeyLike {
  key: string
  ctrlKey: boolean
  metaKey: boolean
  altKey: boolean
  shiftKey: boolean
}

/** Whether a keystroke is the quick-open chord. The editor body asks this
    in the capture phase: Monaco binds Ctrl+P to cursor-up on a Mac and
    would otherwise cancel the event before the console's dispatcher sees
    it. */
export function isQuickOpenKey(event: KeyLike, platform: QuickOpenPlatform): boolean {
  if (event.key.toLowerCase() !== 'p' || event.shiftKey) return false
  if (platform === 'mac') {
    // ⌘P like every editor, and Ctrl+P, the console's registered chord.
    return !event.altKey && event.metaKey !== event.ctrlKey
  }
  return event.altKey && !event.ctrlKey && !event.metaKey
}

/** The query the worker scores: whitespace dropped (a space separates
    words for a person, but the scorer would look for a literal space in
    the path), lowercased and in one spelling, the way the scorer reads the
    path. */
export function normalizeQuickOpenQuery(query: string): string {
  return oneSpelling(query.replace(/\s+/g, '').toLowerCase())
}

/** `Ü` is one character or a `U` and its dots: Finder saves a name the second
    way, a keyboard types the first. */
function oneSpelling(text: string): string {
  return text.normalize('NFC')
}

/** Without accents: `ubersicht` finds `Übersicht`, a typed `ü` still means one. */
function plain(text: string): string {
  return oneSpelling(text.normalize('NFD').replace(/\p{M}/gu, ''))
}

/** A letter of a path, and the same without its accent: a query finds it by
    either, as the scorer does. */
type Letter = readonly [string, string]

/** Lowercase per code point so indices stay aligned with the original
    string; a character whose folded form is longer keeps itself. */
function letters(text: string): Letter[] {
  const single = (folded: string, char: string) => (Array.from(folded).length === 1 ? folded : char)
  return Array.from(text).map((char) => {
    const lower = single(char.toLowerCase(), char)
    return [lower, single(plain(lower), lower)]
  })
}

function indexOfSequence(hay: readonly Letter[], needle: readonly string[], from: number): number {
  if (needle.length === 0) return -1
  for (let start = from; start + needle.length <= hay.length; start += 1) {
    let matched = true
    for (let offset = 0; offset < needle.length; offset += 1) {
      if (!hay[start + offset].includes(needle[offset])) {
        matched = false
        break
      }
    }
    if (matched) return start
  }
  return -1
}

function range(start: number, length: number): number[] {
  return Array.from({ length }, (_, index) => start + index)
}

/** Which code points of `rel` the worker's scorer matched for `query`,
    following its tiers: the whole query inside the file name, then
    anywhere in the path, then the first subsequence in order. `null` when
    the query is not a subsequence at all. */
export function fuzzyMatchIndices(query: string, rel: string): number[] | null {
  const needle = Array.from(normalizeQuickOpenQuery(query))
  if (needle.length === 0) return []
  const hay = letters(rel)
  const slash = rel.lastIndexOf('/')
  const basenameStart = slash === -1 ? 0 : Array.from(rel.slice(0, slash + 1)).length

  const inName = indexOfSequence(hay, needle, basenameStart)
  if (inName !== -1) return range(inName, needle.length)
  const inPath = indexOfSequence(hay, needle, 0)
  if (inPath !== -1) return range(inPath, needle.length)

  const indices: number[] = []
  let qi = 0
  for (let i = 0; i < hay.length && qi < needle.length; i += 1) {
    if (!hay[i].includes(needle[qi])) continue
    indices.push(i)
    qi += 1
  }
  return qi === needle.length ? indices : null
}

export interface HighlightSegment {
  text: string
  hit: boolean
}

/** `text` cut into runs, `hit` where its code points (numbered from
    `offset` in the matched string) are in `indices`. Adjacent hits merge
    into one run. */
export function highlightSegments(
  text: string,
  indices: readonly number[] | null,
  offset = 0,
): HighlightSegment[] {
  const chars = Array.from(text)
  if (chars.length === 0) return []
  const hits = new Set(indices ?? [])
  const segments: HighlightSegment[] = []
  for (let i = 0; i < chars.length; i += 1) {
    const hit = hits.has(offset + i)
    const last = segments[segments.length - 1]
    if (last && last.hit === hit) last.text += chars[i]
    else segments.push({ text: chars[i], hit })
  }
  return segments
}

export interface QuickOpenRow {
  /** Root-relative path as it is on the disk, the key and what opens. */
  rel: string
  /** `rel` in one spelling, for the eye; `name` and `dir` are parts of it. */
  shown: string
  name: string
  dir: string
  /** Matched code points of `shown`; `[]` for a listing, `null` when unknown. */
  indices: number[] | null
  /** Code-point offset of `name` within `shown`. */
  nameOffset: number
}

export function quickOpenRow(rel: string, query: string): QuickOpenRow {
  const shown = oneSpelling(rel)
  const name = basename(shown)
  const dir = dirname(shown)
  return {
    rel,
    shown,
    name,
    dir,
    indices: fuzzyMatchIndices(query, shown),
    nameOffset: dir === '' ? 0 : Array.from(dir).length + 1,
  }
}

/** The worker's ranked path matches as rows: files only, root-relative,
    at most `limit`. Order is the worker's (best first). */
export function toQuickOpenRows(
  root: string,
  matches: readonly { path: string; kind?: 'file' | 'dir' }[],
  query: string,
  limit: number,
): QuickOpenRow[] {
  const rows: QuickOpenRow[] = []
  const seen = new Set<string>()
  for (const match of matches) {
    if (match.kind === 'dir') continue
    const rel = relativeTo(root, match.path)
    if (rel === '' || seen.has(rel)) continue
    seen.add(rel)
    rows.push(quickOpenRow(rel, query))
    if (rows.length >= limit) break
  }
  return rows
}

/** Step the active row with wrap-around; `-1` (nothing active) steps onto
    the first or the last row. */
export function stepQuickOpenIndex(current: number, delta: 1 | -1, count: number): number {
  if (count === 0) return -1
  if (current < 0) return delta === 1 ? 0 : count - 1
  return (current + delta + count) % count
}

/* ── ranking: the files a person actually works in come first ── */

/** How often and how recently a file was opened in this folder. */
export interface FileUse {
  count: number
  /** ms since epoch of the last open. */
  last: number
}

const DAY_MS = 86_400_000

/** One number for "this is a file I work in": opens, faded by age (a week
    halves them), so last month's habit gives way to this morning's. */
export function useScore(use: FileUse | undefined, now: number): number {
  if (!use) return 0
  const ageDays = Math.max(0, (now - use.last) / DAY_MS)
  return use.count * 0.5 ** (ageDays / 7)
}

/** The worker's fuzzy order, with the files in use pulled up and a name
    that starts with the query (what a person types first) ahead of a match
    buried in a folder name. Stable otherwise. */
export function rankQuickOpenRows(
  rows: readonly QuickOpenRow[],
  query: string,
  uses: Readonly<Record<string, FileUse>>,
  now: number,
): QuickOpenRow[] {
  const q = query.toLowerCase()
  return rows
    .map((row, index) => {
      const lower = oneSpelling(row.name.toLowerCase())
      const name = lower.includes(q) ? lower : plain(lower)
      const nameBoost = q === '' ? 0 : name === q ? 12 : name.startsWith(q) ? 8 : name.includes(q) ? 4 : 0
      const useBoost = Math.min(14, Math.log2(1 + useScore(uses[row.rel], now)) * 5)
      return { row, rank: index - nameBoost - useBoost }
    })
    .sort((a, b) => a.rank - b.rank)
    .map((entry) => entry.row)
}

/** The empty query's list: the files in use, best first, then the recent
    ones not already listed, at most `limit`. */
export function inUseRows(
  uses: Readonly<Record<string, FileUse>>,
  recent: readonly string[],
  now: number,
  limit: number,
): QuickOpenRow[] {
  const ranked = Object.entries(uses)
    .map(([rel, use]) => ({ rel, score: useScore(use, now) }))
    .filter((entry) => entry.score > 0.05)
    .sort((a, b) => b.score - a.score)
    .map((entry) => entry.rel)
  const out: string[] = []
  for (const rel of [...recent, ...ranked]) {
    if (out.length >= limit) break
    if (!out.includes(rel)) out.push(rel)
  }
  // Recent first only for the one just left; the rest follow use.
  const [first, ...rest] = out
  const byUse = rest.sort((a, b) => useScore(uses[b], now) - useScore(uses[a], now))
  return (first === undefined ? [] : [first, ...byUse]).map((rel) => quickOpenRow(rel, ''))
}
