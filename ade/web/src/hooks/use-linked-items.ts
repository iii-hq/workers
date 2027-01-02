import { useEffect, useMemo, useRef, useState } from 'react'
import {
  LINKS_CHANGED_FUNCTION_ID,
  type LinkedItem,
  linkedItems,
  readLinkedItems,
  withReadings,
} from '@/lib/linked-items'
import { subscribeObserved } from '@/lib/observe-events'
import type { Conversation } from '@/types/chat'

/** Several readers answer about the same time: one read for all of them. */
export const LINKS_SETTLE_MS = 300

/**
 * What the chat `holder` is linked to, with how it stands. The metadata names
 * the items at once; the harness is asked how they stand while `active` (they
 * are in sight), again when it says that something changed, and when `since`
 * does. Where it can't say, the items stay as the metadata has them.
 */
export function useLinkedItems(
  holder: Pick<Conversation, 'id' | 'sessionMetadata'>,
  active: boolean,
  since: unknown,
): LinkedItem[] {
  const { id, sessionMetadata } = holder
  const items = useMemo(
    () => linkedItems({ sessionMetadata }),
    [sessionMetadata],
  )
  const [read, setRead] = useState<{ id: string; items: LinkedItem[] }>()
  const [changed, setChanged] = useState(0)
  const latest = useRef(0)
  const on = active && items.length > 0

  useEffect(() => {
    if (!on) return
    let alive = true
    let settle: ReturnType<typeof setTimeout> | undefined
    let off: (() => void) | undefined
    subscribeObserved(
      LINKS_CHANGED_FUNCTION_ID,
      { filters: { 'input.session_id': { $eq: id } } },
      () => {
        settle ??= setTimeout(() => {
          settle = undefined
          setChanged((count) => count + 1)
        }, LINKS_SETTLE_MS)
      },
      { handler: 'iii::console::linked-items' },
    ).then(
      (dispose) => {
        if (alive) off = dispose
        else dispose()
      },
      // Without it a turn's end still reads them again.
      () => {},
    )
    return () => {
      alive = false
      clearTimeout(settle)
      off?.()
    }
  }, [on, id])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `since` and `changed` read again
  useEffect(() => {
    if (!on) return
    latest.current += 1
    const own = latest.current
    readLinkedItems(id).then(
      (items) => {
        // A later one has it, or will.
        if (own === latest.current) setRead({ id, items })
      },
      // What was read before stays, and the bare link when nothing was.
      () => {},
    )
  }, [on, id, since, changed])

  return useMemo(
    () => (read?.id === id ? withReadings(items, read.items) : items),
    [items, read, id],
  )
}
