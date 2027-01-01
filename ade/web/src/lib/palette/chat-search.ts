/**
 * Chats found by what was said in them: `session::search` hits as palette
 * rows.
 *
 * The server matches fuzzily (word starts, typos) over titles and message
 * text, and says where: ranges in the title, and a snippet of the best
 * message. Rows keep the local chat row's id (`chat:<id>`), so a hit replaces
 * the title-only row and lands in recents like any chat.
 */

import { Archive } from '@iii-workers/icons'
import { formatRelative } from '@/lib/relative-age'
import type { SessionSearchHit, TextRange } from '@/lib/sessions/api'
import type { MatchRange, PaletteEntry } from './sources'

/** Characters of context kept before a snippet's first match: enough to
 *  read the match in its sentence, few enough that it is on screen. */
const SNIPPET_LEAD = 24

/**
 * Cut a snippet so its first match sits near the start: the row truncates
 * at its right edge, and a match past it would hide why the chat was found.
 */
export function focusSnippet(
  text: string,
  ranges: readonly TextRange[],
  lead = SNIPPET_LEAD,
): { text: string; ranges: MatchRange[] } {
  const first = ranges[0]?.[0] ?? 0
  if (first <= lead + 1) {
    return { text, ranges: ranges.map(([a, b]) => [a, b] as const) }
  }
  // Start at a word boundary inside the lead, so no word is cut in half.
  let start = first - lead
  const space = text.indexOf(' ', start)
  if (space !== -1 && space < first) start = space + 1
  // With no space to land on, never start on the trailing half of a
  // surrogate pair: the slice would open on a replacement glyph.
  else if (isLowSurrogate(text.charCodeAt(start))) start += 1
  const shift = start - 1 // the `…` takes one unit
  return {
    text: `…${text.slice(start)}`,
    ranges: ranges.map(([a, b]) => [a - shift, b - shift] as const),
  }
}

function isLowSurrogate(unit: number): boolean {
  return unit >= 0xdc00 && unit <= 0xdfff
}

/**
 * The line under a hit's title that says why it was found: the message, else
 * the pull request or the branch. A title hit marks its title instead.
 */
function reason(hit: SessionSearchHit): PaletteEntry['snippet'] {
  // A message that is only an address has no words to show.
  if (hit.snippet?.text)
    return focusSnippet(hit.snippet.text, hit.snippet.ranges)
  const pr = hit.pull_request
  const text = pr ? `${pr.repo}#${pr.number}` : hit.branch
  return text ? { text, ranges: [] } : undefined
}

/** The row that shows the archived matches. */
export const SHOW_ARCHIVE = 'show-archive'

export function archiveRow(
  count: number,
  run: () => void,
  capped = false,
): PaletteEntry {
  return {
    id: SHOW_ARCHIVE,
    kind: 'chat',
    title: `${count}${capped ? '+' : ''} more in archived chats`,
    titleRanges: [],
    icon: Archive,
    run,
  }
}

export interface SearchableChat {
  id: string
  title: string
  /** Milliseconds since epoch; the row's age tag. */
  updatedAt: number
}

/**
 * Rows for the hits among `chats`, in the server's order: the chats the
 * sidebar shows and the older ones it has not loaded (`withUnlistedChats`).
 * Any other hit has no row of its own: a side chat shows in its
 * conversation's side panel.
 */
export function chatSearchEntries(
  hits: readonly SessionSearchHit[],
  chats: ReadonlyMap<string, SearchableChat>,
  open: (id: string) => void,
  /** They are in the archive, which the row then says. */
  archived = false,
): PaletteEntry[] {
  const rows: PaletteEntry[] = []
  for (const hit of hits) {
    const chat = chats.get(hit.session_id)
    if (!chat) continue
    const title = chat.title || 'untitled chat'
    const age = formatRelative(chat.updatedAt)
    rows.push({
      id: `chat:${chat.id}`,
      kind: 'chat',
      title,
      // Two chats can share a title; their ages tell them apart.
      meta: archived ? `Archived · ${age}` : age,
      // A phone has no room for the tag.
      icon: archived ? Archive : undefined,
      // The sidebar may show a title the server has not stored yet; its
      // ranges only fit the title they were measured on.
      titleRanges: title === hit.title ? hit.title_ranges : undefined,
      snippet: reason(hit),
      run: () => open(chat.id),
    })
  }
  return rows
}
