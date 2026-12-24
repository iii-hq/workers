import { useEffect, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'

const PERMISSIONS_LIST_FN = 'claude-code::permissions::list'

/**
 * The permission mode Claude Code runs a conversation in, as its worker
 * reports it (`bypassPermissions` when it was started to skip its prompts).
 * Read when the chat opens, when a turn starts or ends (a turn can restart
 * Claude Code in another mode) and when the connection comes back. `null`
 * until the worker knows the conversation.
 */
export function useClaudePermissionMode(
  /** `null`: not a started chat on Claude Code. */
  sessionId: string | null,
  running: boolean,
): string | null {
  const [read, setRead] = useState<{ sessionId: string; mode: string } | null>(
    null,
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: a turn that starts or ends reads again.
  useEffect(() => {
    if (sessionId === null) return
    let alive = true
    let off: (() => void) | undefined
    const load = async () => {
      const client = await getIiiClient()
      const answer = await client.call<{ mode?: unknown }>(
        PERMISSIONS_LIST_FN,
        { session_id: sessionId },
      )
      const mode = answer?.mode
      if (alive && typeof mode === 'string') setRead({ sessionId, mode })
    }
    // A chat its worker does not know, or an older one: the last mode stays.
    const reload = () => void load().catch(() => {})
    reload()
    void getIiiClient()
      .then((client) => {
        if (!alive) return
        off = client.addConnectionStateListener((state) => {
          if (state === 'connected') reload()
        })
      })
      .catch(() => {})
    return () => {
      alive = false
      off?.()
    }
  }, [sessionId, running])
  return read !== null && read.sessionId === sessionId ? read.mode : null
}
