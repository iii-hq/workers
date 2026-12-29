/** A notice that is up: as what, over which chat, and that the harness knows. */

import type { Notice } from './harness'

/** The harness is starting, or away for a moment. */
const TELL_AGAIN_MS = 2_000
const TELL_AT_MOST = 5

/** A notice as it is up: the same `key` is the same news in other words. */
export interface ShownNotice {
  key: string
  notice: Notice
}

export function sameList(
  a: readonly ShownNotice[],
  b: readonly ShownNotice[],
): boolean {
  const same = (one: ShownNotice, other: ShownNotice) =>
    one.key === other.key && one.notice === other.notice
  return a.length === b.length && a.every((shown, i) => same(shown, b[i]))
}

/** Seen, it is over: nobody has to do anything about it. */
export function goesByItself({ kind, told }: Notice): boolean {
  return kind === 'done' || (told !== undefined && !told.urgent)
}

/**
 * All of a bundle's chats, or it still has something to say. What somebody sent
 * stands in no chat.
 */
export function isOnScreen(
  { kind, session_id, chats }: Notice,
  watched: readonly string[],
): boolean {
  if (kind === 'told') return false
  return (chats ?? [session_id]).every((id) => watched.includes(id))
}

/** The harness waits ten seconds for it, so it is said until it is heard. */
export function confirmShown(window: Window, say: () => Promise<void>): void {
  const attempt = (left: number): Promise<void> =>
    say().catch(() => {
      if (left > 0) window.setTimeout(() => attempt(left - 1), TELL_AGAIN_MS)
    })
  void attempt(TELL_AT_MOST - 1)
}
