import { useLayoutEffect, useMemo, useSyncExternalStore } from 'react'
import { type CarriesOn, useLimitsSaid } from '@/hooks/use-limit-waits'
import { joinedCopies } from '@/lib/joined-copies'
import { limitGap } from '@/lib/limit-gap'
import { isLimited } from '@/lib/status-failure'
import type { Conversation } from '@/types/chat'

/** It carries on, and when is not known yet. */
const SOON: Partial<CarriesOn> = {}
const NONE: ReadonlySet<string> = new Set()

const withCarriesOn = joinedCopies<Partial<CarriesOn> | undefined>(
  (c, carriesOn) => {
    if (carriesOn) return { ...c, carriesOn }
    const { carriesOn: _gone, ...rest } = c
    return rest
  },
)

/** Join the chats that go on by themselves, after their usage limit or once
 *  their provider answers, onto the list, keeping every untouched row's
 *  identity. */
export function withLimitWaits(
  conversations: Conversation[],
  waits: ReadonlyMap<string, CarriesOn>,
  /** Those the harness has yet to say it of (`lib/limit-gap`). */
  soon: ReadonlySet<string> = NONE,
): Conversation[] {
  let changed = false
  const next = conversations.map((c) => {
    const carriesOn = waits.get(c.id) ?? (soon.has(c.id) ? SOON : undefined)
    if (carriesOn === c.carriesOn) return c
    changed = true
    return withCarriesOn(c, carriesOn)
  })
  return changed ? next : conversations
}

/** `withLimitWaits`, memoised on its inputs. `carryOn`: chats do so unless
 *  told otherwise. */
export function useConversationsWithLimitWaits(
  conversations: Conversation[],
  waits: ReadonlyMap<string, CarriesOn>,
  carryOn: boolean,
): Conversation[] {
  const said = useLimitsSaid()
  // Before the paint: "Limited" would show for a frame.
  useLayoutEffect(() => {
    limitGap.observe(
      conversations.map((c) => ({ id: c.id, limited: isLimited(c) })),
      said,
    )
  }, [conversations, said])
  const gap = useSyncExternalStore(
    limitGap.subscribe,
    limitGap.getSnapshot,
    limitGap.getSnapshot,
  )
  const soon = carryOn ? gap : NONE
  return useMemo(
    () => withLimitWaits(conversations, waits, soon),
    [conversations, waits, soon],
  )
}
