import { useEffect, useMemo, useState } from 'react'
import type { NeedsYou } from '@/lib/backend/needs-you'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import type { ChatBackend } from '@/lib/backend/types'
import { isFunctionNotFound } from '@/lib/errors'
import { joinedCopies } from '@/lib/joined-copies'
import type { ChatNeed, Conversation } from '@/types/chat'

/** As the harness gave them, with since when each chat waits. */
type Needs = ReadonlyMap<string, ChatNeed> & Pick<NeedsYou, 'since' | 'below'>

const NONE: Needs = new Map()

/** Whether they were read at all: until then "nothing waits" is a guess. */
export const needsAreKnown = (needs: Needs): boolean => needs !== NONE
/** A read that failed is tried again after this, then twice as late each time. */
const RETRY_MS = 2_000
const RETRY_AT_MOST_MS = 60_000

/**
 * Which sessions wait on the person, kept current by the harness's Needs-you
 * doorbell: one read and one subscription for the whole list. Empty on a
 * backend (or an older harness) that cannot say.
 */
export function useNeedsYou(
  backend: Pick<ChatBackend, 'listNeedsYou' | 'onNeedsYouChanged'>,
  enabled: boolean,
): Needs {
  const [needs, setNeeds] = useState<Needs>(NONE)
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

const withSince = joinedCopies<number | undefined>((c, needsYouSince) => {
  if (needsYouSince !== undefined) return { ...c, needsYouSince }
  const { needsYouSince: _gone, ...rest } = c
  return rest
})

const withBelow = joinedCopies<number | undefined>((c, asksBelow) => {
  if (asksBelow !== undefined) return { ...c, asksBelow }
  const { asksBelow: _gone, ...rest } = c
  return rest
})

/** Join the needs onto the list, keeping every untouched row's identity. */
export function withNeedsYou(
  conversations: Conversation[],
  needs: Needs,
): Conversation[] {
  let changed = false
  const next = conversations.map((c) => {
    const needsYou = needs.get(c.id)
    const since = needsYou && needs.since?.get(c.id)
    const below = needs.below?.get(c.id)
    if (
      needsYou === c.needsYou &&
      since === c.needsYouSince &&
      below === c.asksBelow
    )
      return c
    changed = true
    let joined = needsYou === c.needsYou ? c : withNeed(c, needsYou)
    if (since !== joined.needsYouSince) joined = withSince(joined, since)
    return below === joined.asksBelow ? joined : withBelow(joined, below)
  })
  return changed ? next : conversations
}

/** The list with what each chat needs from the person, while it is shown. */
export function useConversationsWithNeeds(
  conversations: Conversation[],
  needs: Needs,
): Conversation[] {
  return useMemo(
    () => withNeedsYou(conversations, needs),
    [conversations, needs],
  )
}
