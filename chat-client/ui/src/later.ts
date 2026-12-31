import type { Scheduled } from './api'

export const NEEDS_A_MACHINE = 'One of your machines has to be on at that time.'

/** What goes out later in a conversation, or in a thread of it. What could not go is told where it is listed. */
export const waitsIn = (all: readonly Scheduled[], conversation: string, thread?: string | null): Scheduled[] =>
  all.filter(
    (s) => !s.problem && s.place?.conversation === conversation && (s.place.thread ?? null) === (thread ?? null),
  )

/** "3 messages go out, the first tomorrow at 9:00". */
export function goesOut(waits: readonly Scheduled[]): string {
  const [first] = [...waits].sort((a, b) => a.at - b.at)
  if (!first) return ''
  return waits.length === 1
    ? `1 message goes out ${first.words}`
    : `${waits.length} messages go out, the first ${first.words}`
}
