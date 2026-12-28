// From T3 Code (MIT), see ade/NOTICE.
import type { OnLines, Talk, TalkReply } from '../types'

/** What a review came to, in words; `null` when it only comments. */
export function verdictOf({
  kind,
  name,
}: Pick<Talk, 'kind' | 'name'>): { label: string; tone: string } | null {
  if (kind !== 'review' || !name) return null
  switch (name.toLowerCase().replaceAll('-', '_')) {
    case 'approved':
      return { label: 'Approved', tone: 'text-ok' }
    case 'changes_requested':
      return { label: 'Changes requested', tone: 'text-warn' }
    case 'dismissed':
      return { label: 'Review dismissed', tone: 'text-ink-faint' }
    default:
      return null
  }
}

type Hideable = Pick<Talk | TalkReply, 'hidden'>

/** Not for everybody, but for the person who reads here: marked, not hidden. */
export const isInternal = ({ hidden }: Hideable) => hidden === 'internal'

/** What the service holds back, in words; `null` when it doesn't. */
export const hiddenAs = (one: Hideable): string | null =>
  one.hidden && !isInternal(one)
    ? `Hidden as ${one.hidden.replaceAll(/[-_]/g, ' ')}`
    : null

/** Why it is folded, in words; `null` when it is open to read. */
export function foldedWhy(entry: Talk): string | null {
  if (entry.resolved) return 'Resolved'
  const hidden = hiddenAs(entry)
  if (hidden) return hidden
  if (entry.name === 'dismissed') return 'Review dismissed'
  return null
}

/** `src/tide.ts:12-14`, by the new file where it has a line there. */
export function placeOf(on: OnLines): string {
  const line = on.new_line ?? on.old_line
  if (!line) return on.path
  const start = on.new_line ? on.start_new_line : on.start_old_line
  return start && start !== line
    ? `${on.path}:${start}-${line}`
    : `${on.path}:${line}`
}

/** What people said, without what happened and without empty reviews. */
export const conversations = (talk: readonly Talk[]): Talk[] =>
  talk.filter(
    (entry) =>
      entry.kind === 'comment' ||
      entry.kind === 'thread' ||
      (entry.kind === 'review' &&
        (!!entry.body?.value.trim() || verdictOf(entry) !== null)),
  )

/**
 * The service's order from its other end. Threads stay behind the review
 * they belong to; nothing is ever sorted by its time.
 */
export function newestFirst(talk: readonly Talk[]): Talk[] {
  const groups: Talk[][] = []
  for (const entry of talk) {
    const last = groups.at(-1)
    if (entry.kind === 'thread' && last?.[0].kind === 'review') last.push(entry)
    else groups.push([entry])
  }
  return groups.reverse().flat()
}

export type TimelineRow =
  | { kind: 'entry'; entry: Talk }
  | { kind: 'comments'; entries: Talk[] }

/** Comments one after the other are one row in the timeline. */
export function timelineRows(talk: readonly Talk[]): TimelineRow[] {
  const rows: TimelineRow[] = []
  for (const entry of talk) {
    const last = rows.at(-1)
    if (entry.kind !== 'comment' || hiddenAs(entry))
      rows.push({ kind: 'entry', entry })
    else if (last?.kind === 'comments') last.entries.push(entry)
    else rows.push({ kind: 'comments', entries: [entry] })
  }
  return rows
}
