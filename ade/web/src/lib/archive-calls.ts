import type { Conversation } from '@/types/chat'

/** A sub-agent or a side chat: `session::archive` refuses it, since it counts
 *  as archived with its main chat. */
export function isChildSession({
  parentId,
  sessionMetadata: metadata,
}: Pick<Conversation, 'parentId' | 'sessionMetadata'>): boolean {
  return (
    Boolean(
      parentId || metadata?.parent_session_id || metadata?.side_chat_of,
    ) ||
    (metadata !== undefined && 'spawned_by' in metadata)
  )
}

/** What a chat is on the server after the last call, and why that isn't what was asked. */
export interface ArchiveResult {
  archived: boolean
  error?: unknown
}

/**
 * Archives and unarchives chats, one call after the other for each: an undo
 * never overtakes the archive it takes back. Only the last wish counts, so
 * whoever asked before it gets the same answer. A call that failed may have
 * gone through all the same, so the session is read before it is reported.
 */
export function createArchiveCalls(io: {
  write: (id: string, archived: boolean) => Promise<void>
  read: (id: string) => Promise<boolean>
  /** Once for all who asked, before any of them hears of it. */
  settled: (id: string, result: ArchiveResult) => void
}) {
  const running = new Map<
    string,
    { wanted: boolean; result: Promise<ArchiveResult> }
  >()

  const run = async (id: string): Promise<ArchiveResult> => {
    for (;;) {
      const asked = running.get(id)?.wanted ?? false
      let archived = asked
      let known = true
      let error: unknown
      try {
        await io.write(id, asked)
      } catch (err) {
        const found = await io.read(id).catch(() => undefined)
        known = found !== undefined
        archived = found ?? !asked
        if (archived !== asked) error = err
      }
      const wanted = running.get(id)?.wanted ?? asked
      // Nobody has changed their mind, or it is known to be what they want.
      if (wanted === asked || (known && wanted === archived)) {
        running.delete(id)
        const result =
          error !== undefined && wanted === asked
            ? { archived, error }
            : { archived }
        io.settled(id, result)
        return result
      }
    }
  }

  return {
    set(id: string, archived: boolean): Promise<ArchiveResult> {
      const current = running.get(id)
      if (current) {
        current.wanted = archived
        return current.result
      }
      const entry = { wanted: archived } as {
        wanted: boolean
        result: Promise<ArchiveResult>
      }
      running.set(id, entry)
      entry.result = run(id)
      return entry.result
    },
    /** What was asked for a chat whose calls are still on their way. */
    wanted: (id: string): boolean | undefined => running.get(id)?.wanted,
  }
}
