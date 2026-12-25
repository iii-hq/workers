import { useCallback, useEffect, useRef, useState } from 'react'
import type { ChatBackend } from '@/lib/backend/types'
import { getIiiClient } from '@/lib/iii-client'
import { useWorkersChanged } from './use-workers-changed'

const PERMISSIONS_LIST_FN = 'claude-code::permissions::list'
/** Several things happen at once when a card is answered: one read for all. */
const SETTLES_MS = 300

/**
 * The permission mode Claude Code runs a conversation in, as its worker works
 * it out from the rules, its start and the settings (`bypassPermissions` when
 * it was started to skip its prompts). `null` until the worker knows the
 * conversation.
 *
 * Read when the chat opens and whenever the mode may be another one: `moment`
 * changes (a turn starts or ends, a message or a tool call is there), a card
 * was answered, which can allow more for the session, a worker came or went,
 * the connection is back.
 */
export function useClaudePermissionMode(
  /** `null`: not a started chat on Claude Code. */
  sessionId: string | null,
  moment: string,
  onAskChanged: ChatBackend['onAskChanged'],
): string | null {
  const [read, setRead] = useState<{ sessionId: string; mode: string } | null>(
    null,
  )
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const newest = useRef(0)
  const load = useCallback(async () => {
    if (sessionId === null) return
    newest.current += 1
    const mine = newest.current
    try {
      const client = await getIiiClient()
      const answer = await client.call<{ mode?: unknown }>(
        PERMISSIONS_LIST_FN,
        { session_id: sessionId },
      )
      const mode = answer?.mode
      if (mine === newest.current && typeof mode === 'string') {
        setRead({ sessionId, mode })
      }
    } catch {
      // A chat its worker does not know, or an older one: the last mode stays.
    }
  }, [sessionId])
  const loadSoon = useCallback(() => {
    clearTimeout(timer.current)
    timer.current = setTimeout(() => void load(), SETTLES_MS)
  }, [load])

  useEffect(() => {
    void load()
    return () => {
      newest.current += 1
      clearTimeout(timer.current)
    }
  }, [load])
  const seen = useRef(moment)
  useEffect(() => {
    if (seen.current === moment) return
    seen.current = moment
    loadSoon()
  }, [loadSoon, moment])
  useEffect(
    () =>
      sessionId === null ? undefined : onAskChanged?.(sessionId, loadSoon),
    [sessionId, onAskChanged, loadSoon],
  )
  useWorkersChanged({
    enabled: sessionId !== null,
    fnId: 'iii::chat::claude-permission-mode',
    onChange: loadSoon,
  })
  useEffect(() => {
    if (sessionId === null) return
    let alive = true
    let off: (() => void) | undefined
    void getIiiClient()
      .then((client) => {
        if (!alive) return
        off = client.addConnectionStateListener((state) => {
          if (state === 'connected') loadSoon()
        })
      })
      .catch(() => {})
    return () => {
      alive = false
      off?.()
    }
  }, [sessionId, loadSoon])
  return read !== null && read.sessionId === sessionId ? read.mode : null
}
