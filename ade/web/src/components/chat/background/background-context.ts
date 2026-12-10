import { createContext, useContext } from 'react'
import type { BackgroundItem, MonitorEvent } from './background-items'

/**
 * What the transcript reads of a conversation's background work: the chip
 * on a call that started a shell, the live card under a Monitor call. Null
 * outside a conversation acp-client follows, so a call row draws nothing
 * extra there.
 */
export interface BackgroundCalls {
  byToolCallId: ReadonlyMap<string, BackgroundItem>
  events: (id: string) => readonly MonitorEvent[]
  stopError: (id: string) => string | undefined
  /** Opens the item's output (a shell) or its whole feed (a monitor). */
  open: (id: string) => void
  stop: (id: string) => Promise<void>
}

export const BackgroundCallsContext = createContext<BackgroundCalls | null>(
  null,
)

export function useBackgroundCalls(): BackgroundCalls | null {
  return useContext(BackgroundCallsContext)
}
