import { useCallback, useEffect, useRef, useState } from 'react'
import type { Message } from '@/types/chat'
import type { ShowInTranscript } from './BackgroundItemView'
import type { BackgroundItem } from './background-items'

/** At most this many older pages are read looking for one call. */
export const FIND_CALL_PAGES = 20

type Found = Awaited<ReturnType<ShowInTranscript>>

interface Hunt {
  toolCallId: string
  pages: number
  loading: boolean
  /**
   * The oldest loaded row when the last page was asked for (`null`: none);
   * absent before the first. A read that leaves it there moved nothing.
   */
  oldest?: string | null
  resolve: (found: Found) => void
}

export interface ShowBackgroundCallDeps {
  /** The session whose transcript this is. */
  sessionId: string
  /** The conversation's loaded transcript. */
  messages: readonly Message[]
  /** History above the loaded window. */
  hasMore: boolean
  loadingOlder: boolean
  /** Why the last read of an older page failed, if it did. */
  historyError?: string
  /** Reads the page above the loaded window. */
  loadOlder?: () => Promise<void>
  /** Opens another conversation (a sub-agent's) beside this one. */
  openConversation?: (sessionId: string) => void
  /** Lands on a loaded row (the transcript scrolls to it and marks it). */
  focus: (messageId: string) => void
}

function findCall(
  messages: readonly Message[],
  toolCallId: string,
): Message | undefined {
  return messages.find(
    (message) =>
      message.role === 'function-call' && message.functionCallId === toolCallId,
  )
}

/** The other transcript that holds an item's call (a sub-agent's), if any. */
function elsewhere(
  item: BackgroundItem,
  sessionId: string,
): string | undefined {
  if (item.transcriptSessionId)
    return item.transcriptSessionId === sessionId
      ? undefined
      : item.transcriptSessionId
  return item.subagentSessionId
}

/**
 * "Show in transcript" from a background item's view: a call on a loaded
 * page (a placeholder too) is landed on at once; one above the loaded window
 * is looked for page by page; a sub-agent's item (`transcript_session_id`
 * another session) opens the sub-agent's own transcript, where its call is.
 * When none of that finds it, the answer is `missing` and the view stays
 * open saying so. A page that fails to load, or loads and moves nothing,
 * ends the search as `failed`: the view says so and can try again.
 */
export function useShowBackgroundCall(deps: ShowBackgroundCallDeps): {
  show: ShowInTranscript
  searching: boolean
  drop: () => void
} {
  const depsRef = useRef(deps)
  depsRef.current = deps
  const [hunt, setHunt] = useState<Hunt | null>(null)

  const show = useCallback((item: BackgroundItem): Promise<Found> => {
    const current = depsRef.current
    const other = elsewhere(item, current.sessionId)
    if (other) {
      if (!current.openConversation) return Promise.resolve('missing')
      current.openConversation(other)
      return Promise.resolve('opened')
    }
    const found = findCall(current.messages, item.toolCallId)
    if (found) {
      current.focus(found.id)
      return Promise.resolve('shown')
    }
    if (!current.loadOlder || !current.hasMore)
      return Promise.resolve('missing')
    return new Promise<Found>((resolve) => {
      setHunt((prev) => {
        prev?.resolve('missing')
        return {
          toolCallId: item.toolCallId,
          pages: 0,
          loading: false,
          resolve,
        }
      })
    })
  }, [])

  const { messages, hasMore, loadingOlder, historyError, loadOlder, focus } =
    deps
  useEffect(() => {
    if (!hunt) return
    const found = findCall(messages, hunt.toolCallId)
    if (found) {
      focus(found.id)
      hunt.resolve('shown')
      setHunt(null)
      return
    }
    if (hunt.loading || loadingOlder) return
    const oldest = messages[0]?.id ?? null
    if (
      hunt.oldest !== undefined &&
      hasMore &&
      (historyError !== undefined || oldest === hunt.oldest)
    ) {
      hunt.resolve('failed')
      setHunt(null)
      return
    }
    if (!loadOlder || !hasMore || hunt.pages >= FIND_CALL_PAGES) {
      hunt.resolve('missing')
      setHunt(null)
      return
    }
    const next: Hunt = {
      ...hunt,
      pages: hunt.pages + 1,
      loading: true,
      oldest,
    }
    setHunt(next)
    void loadOlder()
      .catch(() => {})
      .finally(() =>
        setHunt((prev) => (prev === next ? { ...next, loading: false } : prev)),
      )
  }, [hunt, messages, hasMore, loadingOlder, historyError, loadOlder, focus])

  const drop = useCallback(
    () =>
      setHunt((current) => {
        current?.resolve('dropped')
        return null
      }),
    [],
  )
  return { show, searching: hunt !== null, drop }
}
