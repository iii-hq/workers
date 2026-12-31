import { useCallback, useEffect, useRef, useState } from 'react'
import type { ChatBackend } from '@/lib/backend/types'
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { useWorkersChanged } from './use-workers-changed'

const PERMISSIONS_LIST_FN = 'claude-code::permissions::list'
const LIMITS_GET_FN = 'harness::limits::get'
/** Several things happen at once when a card is answered: one read for all. */
const SETTLES_MS = 300

export interface ClaudePermissions {
  /** `null` until its worker knows the conversation. */
  mode: string | null
  /** The conversation was started to ask the person (`functions.ask`): its
   *  worker runs it so, and the skip setting doesn't count. `null` until the
   *  harness has said. */
  limited: boolean | null
}

const UNREAD: ClaudePermissions = { mode: null, limited: null }
/** No conversation yet: nothing holds it to asking. */
const NOT_STARTED: ClaudePermissions = { mode: null, limited: false }

/**
 * The permission mode Claude Code runs a conversation in, as its worker works
 * it out from the rules, its start and the settings (`bypassPermissions` when
 * it was started to skip its prompts), and whether the harness holds it to
 * asking.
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
): ClaudePermissions {
  const [read, setRead] = useState<
    (ClaudePermissions & { sessionId: string }) | null
  >(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const newest = useRef(0)
  const load = useCallback(async () => {
    if (sessionId === null) return
    newest.current += 1
    const mine = newest.current
    const note = (said: Partial<ClaudePermissions>) =>
      setRead((last) => ({
        ...(last?.sessionId === sessionId ? last : UNREAD),
        sessionId,
        ...said,
      }))
    // Each counts as it comes, so that neither waits for the other.
    const ask = async (id: string) => {
      try {
        const client = await getIiiClient()
        const answer = await client.call<{ mode?: unknown; limited?: unknown }>(
          id,
          { session_id: sessionId },
        )
        if (mine !== newest.current) return
        const { mode, limited } = answer ?? {}
        note({
          ...(typeof mode === 'string' ? { mode } : {}),
          ...(typeof limited === 'boolean' ? { limited } : {}),
        })
      } catch (error) {
        // What was read last stays: a chat its worker does not know, or a
        // worker from before it could say. A harness without the function holds
        // no chat to asking.
        if (mine !== newest.current) return
        if (id === LIMITS_GET_FN && isFunctionNotFound(error)) {
          note({ limited: false })
        }
      }
    }
    await Promise.all([ask(PERMISSIONS_LIST_FN), ask(LIMITS_GET_FN)])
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
  if (sessionId === null) return NOT_STARTED
  return read?.sessionId === sessionId ? read : UNREAD
}
