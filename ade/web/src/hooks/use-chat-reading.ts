/**
 * What of the chats the person has read, as the engine keeps it
 * (`session::mark-read`, `session::mark-unread`): the same on every device.
 */
import { useCallback, useMemo, useState, useSyncExternalStore } from 'react'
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
  /** They have seen what the chat had to say at `upTo`. With an error, `kept`
   *  is the earlier time the engine took, if it took one. */
  read: (id: string, upTo: number) => Promise<MarkResult & { kept?: number }>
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
  const read = useCallback(
    async (id: string, upTo: number) => {
      let kept: number | undefined
      const result = await mark(
        id,
        upTo,
        async () => {
          const meta = await markSessionRead(id, upTo)
          // The engine takes no time that is still ahead of its own clock.
          kept = readAtIn(meta.metadata)
          if ((kept ?? upTo) < upTo)
            throw new Error('the engine is not there yet')
          return meta
        },
        (readAt) => readAt >= upTo,
      )
      return { ...result, kept }
    },
    [mark],
  )
  const unread = useCallback(
    (id: string, since: number) =>
      mark(
        id,
        since - 1,
        () => markSessionUnread(id),
        // A turn that ended meanwhile is what is unread now.
        (readAt) => readAt < since,
      ),
    [mark],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: another version answers something else.
  const readAt = useCallback((id: string) => reads.get(id), [reads, version])
  return useMemo(
    () => ({ available, asking, readAt, read, unread }),
    [available, asking, readAt, read, unread],
  )
}
