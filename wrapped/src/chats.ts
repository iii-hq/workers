import { type Chat, type Entry, isOfYear, type Session } from './history.ts'

/** Calls one function on the bus. */
export type Call = (functionId: string, payload: Record<string, unknown>) => Promise<unknown>

const PAGE = 500
/** Chats read at the same time: enough to be quick, few enough to leave the store to others. */
const AT_ONCE = 6

interface Page {
  next_cursor?: string | null
}

interface SessionPage extends Page {
  sessions: Session[]
}

async function* pages<P extends Page>(call: Call, functionId: string, payload: Record<string, unknown>) {
  let cursor: string | null | undefined
  do {
    const page = (await call(functionId, { ...payload, limit: PAGE, ...(cursor ? { cursor } : {}) })) as P
    yield page
    cursor = page.next_cursor
  } while (cursor)
}

/** Keeps what is counted, and nothing else of an entry. */
const bare = ({ entry_id, message }: Entry): Entry => ({
  entry_id,
  message: message && {
    role: message.role,
    timestamp: message.timestamp,
    model: message.model,
    provider: message.provider,
    usage: message.usage && { cost_usd: message.usage.cost_usd },
  },
})

/** Going to another branch of a chat leaves its `updated_at` alone, so after this long a chat is read again anyway. */
const FRESH_MS = 10 * 60_000

/**
 * Reads the chats of a year. A chat that did not change since the last time is
 * not read again.
 */
export function createChatReader(call: Call, now: () => number) {
  const known = new Map<string, { updatedAt: number; readAt: number; entries: readonly Entry[] }>()

  const entriesOf = async ({ session_id, updated_at }: Session) => {
    const hit = known.get(session_id)
    if (hit?.updatedAt === updated_at && now() - hit.readAt < FRESH_MS) return hit.entries
    const entries: Entry[] = []
    const payload = { session_id, roles: ['user', 'assistant', 'custom'], content: 'usage' }
    for await (const page of pages<Page & { messages: Entry[] }>(call, 'session::messages', payload))
      for (const entry of page.messages) entries.push(bare(entry))
    known.set(session_id, { updatedAt: updated_at, readAt: now(), entries })
    return entries
  }

  return async (from: number, until: number): Promise<{ chats: Chat[]; unread: number }> => {
    const sessions = new Map<string, Session>()
    const add = (page: SessionPage) => {
      for (const session of page.sessions) if (isOfYear(session, from, until)) sessions.set(session.session_id, session)
    }
    let read = 0
    for await (const page of pages<SessionPage>(call, 'session::list', { kinds: ['user'] })) {
      add(page)
      read += 1
      // Newest first: the rest of the list is older than the year.
      if ((page.sessions.at(-1)?.updated_at ?? 0) < from) break
    }
    // A chat that changed while the later pages were read moved to the front, past the reader.
    if (read > 1) add((await call('session::list', { kinds: ['user'], limit: PAGE })) as SessionPage)
    for (const id of known.keys()) if (!sessions.has(id)) known.delete(id)
    const queue = Array.from(sessions.values()).sort((a, b) => a.created_at - b.created_at)
    const chats: (Chat | null)[] = queue.map(() => null)
    const failures: unknown[] = []
    let next = 0
    const worker = async () => {
      for (let index = next++; index < queue.length; index = next++) {
        const session = queue[index]!
        try {
          chats[index] = { session, entries: await entriesOf(session) }
        } catch (error) {
          // One chat that cannot be read, such as one just deleted, does not cost the whole year.
          failures.push(error)
        }
      }
    }
    await Promise.all(Array.from({ length: AT_ONCE }, worker))
    const found = chats.filter((chat) => chat !== null)
    if (failures.length > 0) {
      const [cause] = failures
      // What an error quotes could be a piece of a message.
      const why = (cause instanceof Error ? cause.message : String(cause)).replace(/"[^"]*"/g, '"…"')
      if (found.length === 0)
        throw new Error(
          `No chat of this year could be read. Is session-manager running? session::messages said: ${why}`,
        )
      console.warn(`${failures.length} of ${queue.length} chats could not be read. The first one: ${why}`)
    }
    return { chats: found, unread: failures.length }
  }
}
