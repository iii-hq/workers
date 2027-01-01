/**
 * What of the chats the person has read, as the engine keeps it
 * (`session::mark-read`, `session::mark-unread`): the same on every device.
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { readAtIn } from '@/lib/read-marks'
import {
  createSessionMarks,
  type MarkResult,
  type SessionMarks,
} from '@/lib/session-marks'
import {
  getSession,
  markSessionRead,
  markSessionUnread,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'

export interface ChatReading {
  /** The engine keeps it. Without it each browser does, for itself. */
  available: boolean
  /** The engine hasn't said yet whether it does. */
  asking: boolean
  /** How far the person has seen a chat (epoch ms). */
  readAt: (id: string) => number | undefined
  /** They have seen what the chat had to say at `upTo`. When the engine can't
   *  be told, it is told later, also once they have left the chat. */
  read: (id: string, upTo: number) => Promise<MarkResult>
  /** Its last result, of `since`, is for later. */
  unread: (id: string, since: number) => Promise<MarkResult>
}

/** An engine that keeps none. */
export const NO_READING: ChatReading = {
  available: false,
  asking: false,
  readAt: () => undefined,
  read: async () => ({}),
  unread: async () => ({}),
}

/** The first wait before the engine is told again; each is twice the last. */
const RETRY_MS = 30_000
const MAX_RETRY_MS = 300_000

export const readMarks = (soon: (run: () => void) => void) =>
  createSessionMarks<number>({ soon, of: readAtIn, same: Object.is })

export function useChatReading({
  reads,
  enabled,
  onMarked,
}: {
  reads: SessionMarks<number>
  enabled: boolean
  /** The session as it is after a mark. */
  onMarked: (meta: SessionMeta) => void
}): ChatReading {
  const { loaded, readMarks } = useKnownChatCapabilities()
  const offered = readMarks && enabled
  // While session-manager starts again, what is known of its marks still holds.
  const [kept, setKept] = useState(false)
  if (offered && !kept) setKept(true)
  const available = offered || kept
  const asking = enabled && !loaded && !available
  const version = useSyncExternalStore(reads.subscribe, reads.getSnapshot)

  const mark = useCallback(
    (
      id: string,
      at: number,
      call: () => Promise<SessionMeta>,
      reached: (readAt: number) => boolean,
    ): Promise<MarkResult> =>
      reads.ask(
        id,
        new Map([[id, at]]),
        async (began) => {
          const meta = await call()
          reads.read([meta], began)
          onMarked(meta)
        },
        async () => {
          const began = reads.begin()
          const meta = await getSession(id)
          if (!meta) throw new Error('the chat is gone')
          reads.read([meta], began)
        },
        () => {
          const readAt = reads.known(id)
          return readAt !== undefined && reached(readAt)
        },
      ),
    [reads, onMarked],
  )
  /** The newest read of each chat that the engine has not taken yet. */
  const owed = useRef(new Map<string, symbol>())
  useEffect(() => {
    const all = owed.current
    return () => all.clear()
  }, [])
  const markRead = useCallback(
    (id: string, upTo: number) =>
      mark(
        id,
        upTo,
        async () => {
          const meta = await markSessionRead(id, upTo)
          // The engine takes no time that is still ahead of its own clock.
          if ((readAtIn(meta.metadata) ?? upTo) < upTo)
            throw new Error('the engine is not there yet')
          return meta
        },
        (readAt) => readAt >= upTo,
      ),
    [mark],
  )
  const read = useCallback(
    (id: string, upTo: number) => {
      const turn = Symbol(id)
      owed.current.set(id, turn)
      const tell = async (wait: number): Promise<MarkResult> => {
        const result = await markRead(id, upTo)
        if (owed.current.get(id) !== turn) return result
        if (result.error === undefined) {
          owed.current.delete(id)
          return result
        }
        const left = reads.known(id)
        setTimeout(() => {
          if (owed.current.get(id) !== turn) return
          const at = reads.known(id)
          // Deleted, or marked unread on another device since.
          if (left !== undefined && (at === undefined || at < left))
            owed.current.delete(id)
          else void tell(Math.min(wait * 2, MAX_RETRY_MS))
        }, wait)
        return result
      }
      return tell(RETRY_MS)
    },
    [markRead, reads],
  )
  const unread = useCallback(
    (id: string, since: number) => {
      // What they had read before this is not told any more.
      owed.current.delete(id)
      return mark(
        id,
        since - 1,
        () => markSessionUnread(id),
        // A turn that ended meanwhile is what is unread now.
        (readAt) => readAt < since,
      )
    },
    [mark],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: another version answers something else.
  const readAt = useCallback((id: string) => reads.get(id), [reads, version])
  return useMemo(
    () => ({ available, asking, readAt, read, unread }),
    [available, asking, readAt, read, unread],
  )
}
