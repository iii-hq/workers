import { useEffect } from 'react'
import { setItemOpener } from '@/lib/open-item'
import { requestScreenOpen } from '@/lib/panel-context'
import { useItemSources, useItemWorkers } from './api/queries'
import { itemAt, type OpenItem } from './list/address'
import type { ItemKind } from './types'

const SCREENS = { pull_request: 'pull-requests', issue: 'issues' } as const

/** What the next page of its kind opens; the page may still have to load. */
let wanted: { kind: ItemKind; item: OpenItem; at: number } | null = null
const listeners = new Set<() => void>()
/** After that nobody waits for it: the page was not opened after all. */
const WAITS_MS = 60_000

/** Opens an item on its page, beside the chat. */
function openBeside(kind: ItemKind, item: OpenItem): void {
  wanted = { kind, item, at: Date.now() }
  for (const listener of listeners) listener()
  requestScreenOpen({ screen: SCREENS[kind] })
}

/** For the page itself: takes what was asked for, once somebody sees it. */
export function useWanted(
  kind: ItemKind,
  visible: boolean,
  open: (item: OpenItem) => void,
): void {
  useEffect(() => {
    if (!visible) return
    const look = () => {
      if (wanted?.kind !== kind) return
      const { item, at } = wanted
      wanted = null
      if (Date.now() - at < WAITS_MS) open(item)
    }
    look()
    listeners.add(look)
    return () => {
      listeners.delete(look)
    }
  }, [kind, visible, open])
}

/**
 * Has the accounts at hand before anybody clicks, and opens what stands at an
 * address of theirs. Draws nothing.
 */
export default function Accounts() {
  const { workers } = useItemWorkers()
  const pulls = useItemSources('pull_request', workers, true, false).sources
  const issues = useItemSources('issue', workers, true, false).sources
  useEffect(
    () =>
      setItemOpener((address) => {
        // Two workers can share a host, each with one of the two kinds.
        const item =
          itemAt(address, pulls, true) ?? itemAt(address, issues, true)
        if (item)
          openBeside(item.id.startsWith('issue:') ? 'issue' : 'pull_request', {
            ...item,
            url: address,
          })
        return item !== null
      }),
    [pulls, issues],
  )
  return null
}
