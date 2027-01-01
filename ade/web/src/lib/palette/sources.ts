/**
 * What the command palette can reach.
 *
 * The console's subject is the engine and the workers attached to it, so the
 * palette searches that: every connected worker, every function they register,
 * every page the console can show (first-party and worker-injected), the open
 * conversations, the open workspaces, and every console action the shortcut
 * registry knows, so nothing needs a memorised key to reach.
 *
 * Worker and function rows come from the engine at open time rather than a
 * cached list — a worker that just disconnected should not stay searchable, and
 * a worker that just arrived should be there without a reload.
 */

import type { LucideIcon } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { getIiiClient } from '@/lib/iii-client'

export type PaletteKind =
  | 'worker'
  | 'function'
  | 'page'
  | 'chat'
  | 'workspace'
  | 'command'
  | 'action'
  | 'setting'
  | 'file'
  | 'item'

/** A group header: a kind, the recents the empty query opens on, or the
 *  one row a typed query ranked above everything else. */
export type PaletteGroup = PaletteKind | 'recent' | 'best'

/**
 * A leading character picks a mode, the way editors and chat apps do: `>`
 * and `/` commands, `#` files, `@` chats. The rest of the query is the
 * search text.
 */
/**
 * The empty palette is a navigator: it opens pages, workspaces and chats, and
 * jumps to a worker's view. Once the user types, commands, actions and settings
 * join the search so the `All` filter behaves like its name. Functions and files remain
 * behind their prefix or explicit filter because their inventories are large.
 */
export const DEFAULT_KINDS: readonly PaletteKind[] = [
  'page',
  'workspace',
  'chat',
  'worker',
]

export const BARE_SEARCH_KINDS: readonly PaletteKind[] = [
  ...DEFAULT_KINDS,
  'command',
  'action',
  'setting',
]

export const PREFIX_MODES: Record<string, readonly PaletteKind[]> = {
  '>': ['command', 'action'],
  '/': ['command', 'action'],
  '#': ['file'],
  '@': ['chat'],
}

export interface ParsedQuery {
  prefix: string | null
  /** Typed with no prefix under the All filter: the search every source that opts in answers. */
  bare: boolean
  kinds: ReadonlySet<PaletteKind> | null
  text: string
}

export function parseQuery(
  raw: string,
  filter: PaletteKind | 'all',
): ParsedQuery {
  const first = raw[0] ?? ''
  const mode = PREFIX_MODES[first]
  if (mode) {
    return {
      prefix: first,
      bare: false,
      kinds: new Set(mode),
      text: raw.slice(1).trim(),
    }
  }
  const text = raw.trim()
  return {
    prefix: null,
    bare: filter === 'all' && text !== '',
    kinds:
      filter === 'all'
        ? new Set(text ? BARE_SEARCH_KINDS : DEFAULT_KINDS)
        : new Set([filter]),
    text,
  }
}

export interface PaletteEntry {
  id: string
  kind: PaletteKind
  /** Primary line: what the user is looking for. */
  title: string
  /** Secondary line: where it is, or what it does. */
  detail?: string
  /** Right-aligned tag: the owning worker, the page's scope, a status. */
  meta?: string
  /** The tag is a machine value (a worker name, a version), set in mono. */
  metaMono?: boolean
  /** Extra words that should match without being displayed. */
  keywords?: string[]
  /** The keybinding that runs this row, if one is registered for it. Shown
   *  as key caps so the palette teaches the shortcut it duplicates. */
  shortcut?: string
  /** The row's own icon. Pages carry the icon the console already gives them,
   *  so a page looks the same here as it does in the attach menu; anything
   *  without one falls back to its category icon. */
  icon?: LucideIcon
  /** Drawn in place of the icon: a provider's own logo, say. */
  media?: ReactNode
  /** Where the title matched, when the row's own search already knows
   *  (a server-side fuzzy match the palette's scorer cannot reproduce). */
  titleRanges?: readonly MatchRange[]
  /** A line of the content that matched, shown under the title: the
   *  message a chat was found by. Replaces `detail` on the row. */
  snippet?: { text: string; ranges: readonly MatchRange[] }
  run: () => void
}

/**
 * A first-party search the palette runs as the query is typed, beside the
 * worker sources: rows whose answer lives on the server (a chat found by its
 * messages). A row that shares an id with a local row replaces it, so the
 * server's richer answer wins over the title-only one. `unread` counts the
 * matching chats that could not be loaded and have no row for that reason.
 * `onRows` takes the rows that are known before the whole answer is.
 * `more` is what takes longer and nobody should wait for: it goes below.
 */
export type PaletteLiveSearch = (input: {
  text: string
  signal: AbortSignal
  onRows?: (entries: PaletteEntry[]) => void
}) => Promise<
  PaletteLiveAnswer & {
    more?: Promise<PaletteLiveAnswer & { capped?: boolean }>
  }
>

export interface PaletteLiveAnswer {
  entries: PaletteEntry[]
  unread: number
  /** A sentence about what could not be searched. */
  missed?: string
}

export interface EngineSnapshot {
  workers: Array<{
    name: string
    status: string
    version: string
    functionCount: number
  }>
  functions: Array<{ id: string; worker: string; description: string }>
  error: string | null
}

const EMPTY: EngineSnapshot = { workers: [], functions: [], error: null }

function str(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

function reasonText(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason)
}

function num(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : 0
}

/**
 * Read the engine's own inventory. Both calls are best-effort: a palette that
 * opens with pages and chats beats one that refuses to open because a worker
 * list timed out.
 */
export async function readEngine(): Promise<EngineSnapshot> {
  try {
    const client = await getIiiClient()
    // Settled, not all: the two reads are independent, and a worker list that
    // times out should not also cost you the function list.
    const [workerResult, functionResult] = await Promise.allSettled([
      client.call<{ workers?: unknown }>('engine::workers::list', {}),
      client.call<{ functions?: unknown }>('engine::functions::list', {}),
    ])
    const failures = [
      workerResult.status === 'rejected'
        ? reasonText(workerResult.reason)
        : null,
      functionResult.status === 'rejected'
        ? reasonText(functionResult.reason)
        : null,
    ].filter((reason): reason is string => reason !== null)

    const workerResponse =
      workerResult.status === 'fulfilled' ? workerResult.value : undefined
    const functionResponse =
      functionResult.status === 'fulfilled' ? functionResult.value : undefined

    const workerRows = Array.isArray(workerResponse?.workers)
      ? workerResponse.workers
      : []
    const workers = workerRows
      .map((raw) => {
        const row = (raw ?? {}) as Record<string, unknown>
        return {
          name: str(row.name),
          status: str(row.status, 'unknown'),
          version: str(row.version),
          functionCount: num(row.function_count),
        }
      })
      .filter((worker) => worker.name !== '')

    const functionRows = Array.isArray(functionResponse?.functions)
      ? functionResponse.functions
      : []
    const functions = functionRows
      .map((raw) => {
        const row = (raw ?? {}) as Record<string, unknown>
        const id = str(row.function_id) || str(row.id)
        return {
          id,
          worker: str(row.worker_name),
          description: str(row.description),
        }
      })
      .filter((fn) => fn.id !== '')

    return {
      workers,
      functions,
      error: failures.length > 0 ? failures.join('; ') : null,
    }
  } catch (error) {
    // Only a client that never connects lands here; the per-read failures
    // above keep their own partial results.
    return { ...EMPTY, error: reasonText(error) }
  }
}

/**
 * Rank matches the way a keyboard-first surface should: an exact prefix beats a
 * word start, which beats a match anywhere. Subsequence matching (`ewl` finding
 * `engine::workers::list`) comes last, because it is the loosest and would
 * otherwise bury the obvious answers.
 */
/** Kinds whose titles are ids or paths, where `ewl` for `engine::workers::list`
    is a real habit. Prose titles rank by words only, so "ping" never lands
    on "Open settings". */
const SUBSEQUENCE_KINDS: ReadonlySet<PaletteKind> = new Set([
  'worker',
  'function',
  'file',
])

/**
 * Verbs and nouns people use interchangeably for the same intent. "change
 * theme", "switch theme" and "toggle theme" are one request, so a word also
 * matches through its group, a step below a match on the word itself.
 */
const SYNONYM_GROUPS: readonly (readonly string[])[] = [
  ['change', 'switch', 'toggle', 'set', 'pick', 'select'],
  ['open', 'show', 'view', 'go', 'goto', 'jump'],
  ['new', 'create', 'add', 'start'],
  ['close', 'hide', 'dismiss', 'exit'],
  ['delete', 'remove', 'clear'],
  ['find', 'search', 'look'],
  ['settings', 'preferences', 'config', 'configuration', 'options'],
  ['theme', 'appearance', 'mode'],
  ['panel', 'pane', 'column', 'split'],
  ['workspace', 'tab'],
  ['chat', 'conversation', 'session'],
  ['shortcut', 'shortcuts', 'keys', 'keybinding', 'hotkey'],
]

const SYNONYMS = new Map<string, readonly string[]>()
for (const group of SYNONYM_GROUPS) {
  for (const word of group) {
    SYNONYMS.set(
      word,
      group.filter((other) => other !== word),
    )
  }
}

/** A word's own score, or 45 when a synonym appears as a whole word. Whole
 *  words only: "mode" must not find "model". */
function scoreIntent(
  haystacks: string[],
  word: string,
  fuzzy: boolean,
): number {
  const direct = scoreWord(haystacks, word, fuzzy)
  if (direct > 0) return direct
  const others = SYNONYMS.get(word)
  if (!others) return 0
  for (const hay of haystacks) {
    const tokens = hay.split(/[\s:/._-]+/)
    if (others.some((other) => tokens.includes(other))) return 45
  }
  return 0
}

/** A setting stays below what does or opens the thing right away: "tab" is
 *  typed for a new one more often than for how many there may be. */
const SETTING_SHARE = 0.7

export function scoreEntry(entry: PaletteEntry, query: string): number {
  if (!query) return 1
  const score = scoreText(entry, query)
  return entry.kind === 'setting' ? score * SETTING_SHARE : score
}

function scoreText(entry: PaletteEntry, query: string): number {
  const haystacks = [
    entry.title,
    entry.detail ?? '',
    ...(entry.keywords ?? []),
  ].map((value) => value.toLowerCase())
  // Several words match in any order ("file open" finds "Open file…"); the
  // row scores as its weakest word, so every word has to land somewhere.
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const fuzzy = SUBSEQUENCE_KINDS.has(entry.kind)
  if (words.length > 1) {
    let weakest = Number.POSITIVE_INFINITY
    for (const word of words) {
      const score = scoreIntent(haystacks, word, fuzzy)
      if (score === 0) return 0
      weakest = Math.min(weakest, score)
    }
    const whole = scoreWord(haystacks, words.join(' '), fuzzy)
    return Math.max(whole, weakest)
  }
  return scoreIntent(haystacks, words[0] ?? '', fuzzy)
}

function scoreWord(
  haystacks: string[],
  needle: string,
  fuzzy: boolean,
): number {
  if (!needle) return 1
  let best = 0
  for (const [index, hay] of haystacks.entries()) {
    if (!hay) continue
    let score = 0
    if (hay === needle) score = 100
    else if (hay.startsWith(needle)) score = 80
    else {
      const at = hay.indexOf(needle)
      if (at > 0) score = hay[at - 1] === ' ' || hay[at - 1] === ':' ? 60 : 40
    }
    // The name is what you are typing: a hit in the description or a
    // keyword counts for less, so "work" leads with Workers, not with a
    // command that merely lists "worker" among its keywords.
    best = Math.max(best, index === 0 ? score : score * 0.75)
  }
  if (best > 0) return best
  if (!fuzzy) return 0

  // Subsequence: every needle character appears in order.
  const title = haystacks[0]
  let cursor = 0
  for (const char of needle) {
    cursor = title.indexOf(char, cursor)
    if (cursor === -1) return 0
    cursor += 1
  }
  return 20
}

export function filterEntries(
  entries: PaletteEntry[],
  query: string,
  kind: PaletteKind | 'all' | ReadonlySet<PaletteKind> | null,
): PaletteEntry[] {
  const scoped =
    kind === 'all' || kind === null
      ? entries
      : typeof kind === 'string'
        ? entries.filter((entry) => entry.kind === kind)
        : entries.filter((entry) => kind.has(entry.kind))
  if (!query.trim()) return scoped
  return scoped
    .map((entry) => ({ entry, score: scoreEntry(entry, query.trim()) }))
    .filter((row) => row.score > 0)
    .sort((a, b) => b.score - a.score)
    .map((row) => row.entry)
}

/** How many rows of each kind match `query`, whatever kinds the current
 *  mode shows: the filter chips say where the other matches are. */
export function countKinds(
  entries: PaletteEntry[],
  query: string,
): Map<PaletteKind, number> {
  const counts = new Map<PaletteKind, number>()
  for (const entry of filterEntries(entries, query, null)) {
    counts.set(entry.kind, (counts.get(entry.kind) ?? 0) + 1)
  }
  return counts
}

export const KIND_LABEL: Record<PaletteGroup, string> = {
  best: 'Best match',
  recent: 'Recent',
  worker: 'Workers',
  function: 'Functions',
  page: 'Pages',
  chat: 'Chats',
  workspace: 'Workspaces',
  command: 'Commands',
  action: 'Actions',
  setting: 'Settings',
  file: 'Files',
  item: 'Results',
}

/** Group in a fixed order so the list does not reshuffle as scores change. */
export const KIND_ORDER: PaletteKind[] = [
  'page',
  'workspace',
  'chat',
  'worker',
  'file',
  'command',
  'action',
  'setting',
  'item',
  'function',
]

/** Group in a fixed order so the list does not reshuffle as scores change;
    `recent` rows, when given, lead and are not repeated below. `best`, the
    top-scoring row of a typed query, leads on its own when the fixed order
    would otherwise bury it under a weaker group ("new ticket" landing on a
    command below every page). */
export function groupEntries(
  entries: PaletteEntry[],
  recent: PaletteEntry[] = [],
  best: PaletteEntry | null = null,
): Array<[PaletteGroup, PaletteEntry[]]> {
  const ordered = orderedGroups(entries, recent)
  const first = ordered[0]?.[1][0]
  if (!best || !first || first.id === best.id) return ordered
  const rest = ordered
    .map(([group, rows]): [PaletteGroup, PaletteEntry[]] => [
      group,
      rows.filter((row) => row.id !== best.id),
    ])
    .filter(([, rows]) => rows.length > 0)
  return [['best', [best]], ...rest]
}

function orderedGroups(
  entries: PaletteEntry[],
  recent: PaletteEntry[],
): Array<[PaletteGroup, PaletteEntry[]]> {
  const recentIds = new Set(recent.map((entry) => entry.id))
  const groups = new Map<PaletteKind, PaletteEntry[]>()
  for (const entry of entries) {
    if (recentIds.has(entry.id)) continue
    const bucket = groups.get(entry.kind)
    if (bucket) bucket.push(entry)
    else groups.set(entry.kind, [entry])
  }
  const ordered: Array<[PaletteGroup, PaletteEntry[]]> = KIND_ORDER.filter(
    (kind) => groups.has(kind),
  ).map((kind) => [kind, groups.get(kind) as PaletteEntry[]])
  return recent.length > 0 ? [['recent', recent], ...ordered] : ordered
}

/** A half-open `[start, end)` slice of a label that the query matched. */
export type MatchRange = readonly [number, number]

/**
 * Which characters of `text` the query matched, for highlighting. It follows
 * the scorer: each word lands on its best occurrence (a word start before a
 * match inside a word), and an id-like label falls back to the subsequence
 * (`ewl` lighting e, w and l of `engine::workers::list`). Ranges come back
 * sorted and merged.
 */
export function matchRanges(
  text: string,
  query: string,
  kind?: PaletteKind,
): MatchRange[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0 || !text) return []
  const hay = text.toLowerCase()
  const found: Array<[number, number]> = []
  for (const typed of words) {
    // "switch model" lights the "Change" it matched through.
    const tokens = hay.split(/[\s:/._-]+/)
    const word =
      hay.includes(typed) || !SYNONYMS.has(typed)
        ? typed
        : ((SYNONYMS.get(typed) ?? []).find((other) =>
            tokens.includes(other),
          ) ?? typed)
    let at = -1
    for (let from = hay.indexOf(word); from !== -1; ) {
      const boundary = from === 0 || /[\s:/._-]/.test(hay[from - 1])
      if (at === -1) at = from
      if (boundary) {
        at = from
        break
      }
      from = hay.indexOf(word, from + 1)
    }
    if (at !== -1) found.push([at, at + word.length])
  }
  if (found.length === 0 && kind && SUBSEQUENCE_KINDS.has(kind)) {
    const needle = words.join('')
    let cursor = 0
    const chars: Array<[number, number]> = []
    for (const char of needle) {
      const at = hay.indexOf(char, cursor)
      if (at === -1) return []
      chars.push([at, at + 1])
      cursor = at + 1
    }
    found.push(...chars)
  }
  found.sort((a, b) => a[0] - b[0])
  const merged: Array<[number, number]> = []
  for (const range of found) {
    const last = merged.at(-1)
    if (last && range[0] <= last[1]) last[1] = Math.max(last[1], range[1])
    else merged.push([range[0], range[1]])
  }
  return merged
}
