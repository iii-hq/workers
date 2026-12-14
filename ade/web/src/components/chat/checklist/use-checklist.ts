import { useEffect, useState } from 'react'
import type { Checklist } from './checklist'

/**
 * The conversation's checklist, read again whenever `refreshKey` changes (a
 * todo call landed or settled) and when a turn starts or ends. Only the
 * newest read for the current conversation lands; a failed read keeps the
 * list already shown.
 */
export function useChecklist({
  read,
  conversationId,
  draft,
  refreshKey,
  streaming,
}: {
  read: ((sessionId: string) => Promise<Checklist | null>) | undefined
  conversationId: string
  draft: boolean
  refreshKey: string
  streaming: boolean
}): Checklist | null {
  const [state, setState] = useState<{
    id: string
    list: Checklist | null
  } | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: refreshKey and streaming only say when to read again
  useEffect(() => {
    if (!read || draft) return
    let alive = true
    read(conversationId)
      .then((list) => {
        if (alive) setState({ id: conversationId, list })
      })
      .catch(() => {})
    return () => {
      alive = false
    }
  }, [read, conversationId, draft, refreshKey, streaming])
  return state?.id === conversationId ? state.list : null
}
