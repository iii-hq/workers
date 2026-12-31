import { useEffect, useMemo, useState } from 'react'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import type { ChatBackend } from '@/lib/backend/types'
import { isFunctionNotFound } from '@/lib/errors'
import { joinedCopies } from '@/lib/joined-copies'
import type { ChatNeed, Conversation } from '@/types/chat'

const NONE: ReadonlyMap<string, ChatNeed> = new Map()
/** A read that failed is tried again after this, then twice as late each time. */
const RETRY_MS = 2_000
const RETRY_AT_MOST_MS = 60_000

/**
 * Which sessions wait on the person, kept current by the harness's Needs-you
 * doorbell: one read and one subscription for the whole list. Empty on a
 * backend (or an older harness) that cannot say.
 */
function useNeedsYou(
  backend: Pick<ChatBackend, 'listNeedsYou' | 'onNeedsYouChanged'>,
  enabled: boolean,
): ReadonlyMap<string, ChatNeed> {
  const [needs, setNeeds] = useState(NONE)
  const { listNeedsYou, onNeedsYouChanged } = backend
  useEffect(() => {
    if (!enabled || !listNeedsYou) return
    let retry: ReturnType<typeof setTimeout> | undefined
    let delay = RETRY_MS
    let over = false
    // Without another try a row would keep a word that is over by now.
    const read = async () => {
      clearTimeout(retry)
      try {
        const needs = await listNeedsYou()
        delay = RETRY_MS
        return needs
      } catch (error) {
        // An older harness has no index, and won't grow one.
        if (!over && !isFunctionNotFound(error)) {
          retry = setTimeout(() => loader.refresh(), delay)
          delay = Math.min(delay * 2, RETRY_AT_MOST_MS)
        }
        throw error
      }
    }
    const loader = serialRefresh(read, setNeeds)
    // Subscribe before the first read so a change in the gap is not missed.
    const off = onNeedsYouChanged?.(loader.refresh)
    loader.refresh()
    return () => {
      over = true
      off?.()
      clearTimeout(retry)
      loader.reset()
      setNeeds(NONE)
    }
  }, [enabled, listNeedsYou, onNeedsYouChanged])
  return needs
}

const withNeed = joinedCopies<ChatNeed | undefined>((c, needsYou) => {
  if (needsYou) return { ...c, needsYou }
  const { needsYou: _gone, ...rest } = c
  return rest
})

/** Join the needs onto the list, keeping every untouched row's identity. */
export function withNeedsYou(
  conversations: Conversation[],
  needs: ReadonlyMap<string, ChatNeed>,
): Conversation[] {
  let changed = false
  const next = conversations.map((c) => {
    const needsYou = needs.get(c.id)
    if (needsYou === c.needsYou) return c
    changed = true
    return withNeed(c, needsYou)
  })
  return changed ? next : conversations
}

/** The list with what each chat needs from the person, while it is shown. */
export function useConversationsWithNeeds(
  conversations: Conversation[],
  backend: Pick<ChatBackend, 'listNeedsYou' | 'onNeedsYouChanged'>,
  enabled: boolean,
): Conversation[] {
  const needs = useNeedsYou(backend, enabled)
  return useMemo(
    () => withNeedsYou(conversations, needs),
    [conversations, needs],
  )
}
