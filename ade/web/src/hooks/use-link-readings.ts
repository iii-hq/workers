import { useEffect, useMemo, useRef, useState } from 'react'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import { joinedCopies } from '@/lib/joined-copies'
import {
  type LinkReadings,
  type LinkReadingsWatch,
  watchLinkReadings,
} from '@/lib/link-readings'
import { LINKED_ITEMS_KEY, type LinkReading } from '@/lib/linked-items'
import type { Conversation } from '@/types/chat'

const NONE: LinkReadings = new Map()

/** The chats with links of their own: a sub-agent's are on its root. */
function linkedChats(conversations: readonly Conversation[]): string[] {
  return conversations.flatMap(({ id, parentId, sessionMetadata }) => {
    const linked = sessionMetadata?.[LINKED_ITEMS_KEY]
    return !parentId && Array.isArray(linked) && linked.length > 0 ? [id] : []
  })
}

/**
 * How the linked items of `conversations` stand, while `enabled` (the list is
 * out). Empty on a harness that can't say. What was read stays while a harness is
 * away, and goes when one is back that can't say.
 */
function useLinkReadings(
  conversations: readonly Conversation[],
  enabled: boolean,
): LinkReadings {
  const { links, linkStandings } = useChatCapabilities(enabled)
  const [readings, setReadings] = useState(NONE)
  const [seen, setSeen] = useState(false)
  if (linkStandings && !seen) setSeen(true)
  // It links, and can't say how the links stand.
  if (links && !linkStandings && seen) setSeen(false)
  const watch = useRef<LinkReadingsWatch>(null)
  const latest = useRef({ readings: NONE, ids: [] as string[] })

  // The list is another with every word of a reply, its links hardly ever.
  const key = useMemo(
    () => JSON.stringify(linkedChats(conversations)),
    [conversations],
  )
  useEffect(() => {
    latest.current.ids = JSON.parse(key)
    watch.current?.want(latest.current.ids)
  }, [key])

  const on = enabled && seen
  useEffect(() => {
    if (!on) return
    let over = false
    getIiiClient().then(
      (client) => {
        if (over) return
        const { readings, ids } = latest.current
        const changed = (next: LinkReadings) => {
          latest.current.readings = next
          setReadings(next)
        }
        watch.current = watchLinkReadings(client, changed, readings)
        watch.current.want(ids)
      },
      // No engine: nothing to read, and the links are shown all the same.
      () => {},
    )
    return () => {
      over = true
      watch.current?.stop()
      watch.current = null
    }
  }, [on])

  // The harness is back: it may have been told things meanwhile.
  useEffect(() => {
    if (linkStandings) watch.current?.refresh()
  }, [linkStandings])
  return seen ? readings : NONE
}

/** Each list reads for itself, so it keeps copies of its own: two lists with
 *  one set would undo each other's with every word of a reply. */
export const linkReadingCopies = () =>
  joinedCopies<readonly LinkReading[] | undefined>((c, linkReadings) => {
    if (linkReadings) return { ...c, linkReadings }
    const { linkReadings: _gone, ...rest } = c
    return rest
  })

/** Join the readings onto the list, keeping every untouched row's identity. */
export function withLinkReadings(
  conversations: Conversation[],
  readings: LinkReadings,
  withReading: ReturnType<typeof linkReadingCopies>,
): Conversation[] {
  let changed = false
  const next = conversations.map((c) => {
    const linkReadings = readings.get(c.id)
    if (linkReadings === c.linkReadings) return c
    changed = true
    return withReading(c, linkReadings)
  })
  return changed ? next : conversations
}

/** A list with how what each of its chats is linked to stands. */
function useWithLinkReadings(
  conversations: Conversation[],
  readings: LinkReadings,
): Conversation[] {
  const [copies] = useState(linkReadingCopies)
  return useMemo(
    () => withLinkReadings(conversations, readings, copies),
    [conversations, readings, copies],
  )
}

/** The same for the chats of the list and the archived ones, read together. */
export function useConversationsWithLinkReadings(
  conversations: Conversation[],
  archived: Conversation[],
  enabled: boolean,
): { listed: Conversation[]; archived: Conversation[] } {
  const both = useMemo(
    () => [...conversations, ...archived],
    [conversations, archived],
  )
  const readings = useLinkReadings(both, enabled)
  return {
    listed: useWithLinkReadings(conversations, readings),
    archived: useWithLinkReadings(archived, readings),
  }
}
