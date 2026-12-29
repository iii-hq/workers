import { isFromPerson } from '@/lib/draft-after-break'
import { readQueued } from '@/lib/queued-messages'
import { fetchTranscriptTail } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'

const READ_MS = 10_000
/** The newest entries; further back only when what was seen isn't among them. */
const TAIL_LIMITS = [15, 200]

/**
 * Whether a person has written in a chat since it was last seen here, so that
 * a message that waited for the connection would go into another conversation
 * than the one it was written for. What the agent says does not count.
 *
 * `seen`: the last entry this browser showed, `null` for an empty chat.
 * `known`: entries that are no news either, like what was queued then and what
 * went out from here since. `unknown` when it can't be told: the chat was
 * rewound, or nobody answers.
 */
export async function chatWentOn(
  sessionId: string,
  seen: string | null,
  known: ReadonlySet<string> = new Set(),
): Promise<'no' | 'yes' | 'unknown'> {
  try {
    // The queue first: a message only ever moves from there to the others.
    const queued = await readQueued(sessionId, READ_MS)
    for (const limit of TAIL_LIMITS) {
      const { items, hasMore } = await fetchTranscriptTail(sessionId, {
        limit,
        timeoutMs: READ_MS,
      })
      const at = items.findIndex(({ entry_id }) => entry_id === seen)
      const seesAll = at >= 0 || (seen === null && !hasMore)
      if (!seesAll && hasMore && limit !== TAIL_LIMITS.at(-1)) continue
      const news = [...items.slice(at + 1), ...queued].filter(
        ({ entry_id }) => !known.has(entry_id),
      )
      if (!seesAll) return 'unknown'
      return transcriptToMessages(news).some(isFromPerson) ? 'yes' : 'no'
    }
  } catch {
    // Nobody answers.
  }
  return 'unknown'
}
