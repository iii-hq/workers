import { useEffect, useState } from 'react'
import type { ChecklistState } from './checklist'

const NONE: ChecklistState = { list: null, finished: [] }

/**
 * The conversation's checklists, read again whenever `refreshKey` changes (a
 * todo call landed or settled) and when a turn starts or ends. Only the
 * newest read for the current conversation lands; a failed read keeps the
 * lists already shown.
 */
export function useChecklist({
  read,
  conversationId,
  draft,
  refreshKey,
  streaming,
}: {
  read: ((sessionId: string) => Promise<ChecklistState>) | undefined
  conversationId: string
  draft: boolean
  refreshKey: string
  streaming: boolean
}): ChecklistState {
  const [state, setState] = useState<{
    id: string
    lists: ChecklistState
  } | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: refreshKey and streaming only say when to read again
  useEffect(() => {
    if (!read || draft) return
    let alive = true
    read(conversationId)
      .then((lists) => {
        if (alive) setState({ id: conversationId, lists })
      })
      .catch(() => {})
    return () => {
      alive = false
    }
  }, [read, conversationId, draft, refreshKey, streaming])
  return state?.id === conversationId ? state.lists : NONE
}
