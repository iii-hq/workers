/**
 * `compaction.background` of the chat settings, pure: the harness writes a
 * conversation's summary beside the turn, before it is due, and swaps it in
 * between two steps or turns. Off by default. A harness without it leaves
 * `background` out of its answer, and the switch hides.
 */
export interface BackgroundSummary {
  on: boolean
}

export const BACKGROUND_LABEL = 'Write the summary in the background'
export const BACKGROUND_HINT =
  "The summary is started when a chat is nearly full, so you don't wait for it. It counts toward your usage even when it isn't used."

/** Null when the harness sent none. */
export function parseBackgroundSummary(
  settings: Record<string, unknown> | null | undefined,
): BackgroundSummary | null {
  const raw = settings?.compaction
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  // `compaction` came first with the idle setting alone.
  const { background } = raw as Record<string, unknown>
  return typeof background === 'boolean' ? { on: background } : null
}
