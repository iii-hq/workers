import { isFromPerson } from '@/lib/draft-after-break'
import { readQueued } from '@/lib/queued-messages'
import { fetchTranscriptTail } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'

const READ_MS = 10_000
/** The newest entries; further back only when what was seen isn't among them. */
const TAIL_LIMITS = [15, 200]
/** A message that was just sent is in neither place for a moment: the harness
 *  reads the agent and the folder's rules before it writes it down. */
const LOOK_AGAIN_MS = 2_000

/**
 * Whether a person has written in a chat since it was last seen here, so that
 * a message that waited for the connection would go into another conversation
 * than the one it was written for. What an agent or an automation says does
 * not count.
 *
 * `seen`: the last entry this browser showed, `null` when it showed none. A
 * chat no person has written in is the same as before then.
 * `known`: entries that are no news either, like what was queued at that time.
 * `unknown` when it can't be told: the chat was rewound, or nobody answers.
 */
export async function chatWentOn(
  sessionId: string,
  seen: string | null,
  known: ReadonlySet<string> = new Set(),
): Promise<'no' | 'yes' | 'unknown'> {
  const first = await lookOnce(sessionId, seen, known)
  if (first !== 'no') return first
  await new Promise((resolve) => setTimeout(resolve, LOOK_AGAIN_MS))
  return lookOnce(sessionId, seen, known)
}

async function lookOnce(
  sessionId: string,
  seen: string | null,
  known: ReadonlySet<string>,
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
      if (at < 0 && hasMore) continue
      if (at < 0 && seen !== null) return 'unknown'
      const news = [...items.slice(at + 1), ...queued].filter(
        // The harness marks what no person wrote with an `origin`, and what a
        // person said aloud with `spoken`.
        ({ entry_id, origin }) =>
          (!origin || 'spoken' in origin) && !known.has(entry_id),
      )
      if (!transcriptToMessages(news).some(isFromPerson)) return 'no'
      return seen === null ? 'unknown' : 'yes'
    }
  } catch {
    // Nobody answers.
  }
  return 'unknown'
}
