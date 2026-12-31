import { useCallback, useEffect, useRef, useState } from 'react'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  DEFAULT_APPROVAL_SETTINGS,
  getApprovalSettings,
  type PermissionMode,
  addAlwaysAllow as rpcAddAlwaysAllow,
  approveAlways as rpcApproveAlways,
  removeAlwaysAllow as rpcRemoveAlwaysAllow,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import {
  isConnectionLost,
  isNotConnected,
  onEngineReturned,
} from '@/lib/engine-return'

interface UseApprovalSettingsResult {
  settings: ApprovalSettings
  loaded: boolean
  setMode(mode: PermissionMode): Promise<void>
  addAlwaysAllow(functionId: string): Promise<void>
  removeAlwaysAllow(functionId: string): Promise<void>
  approveAlways(functionId: string, namespace?: string): Promise<void>
}

/**
 * Per-conversation approval settings hook. Loads on mount and on session
 * change; mutators write through to the backend and refresh local state.
 *
 * Each mutator returns a Promise so callers can chain UI feedback. Errors
 * are swallowed and logged in dev — the user-facing fallback is the prompt
 * still appearing (Manual mode default). `approveAlways` rejects as well: the
 * call it was given for keeps waiting, and its card says why.
 */
export function useApprovalSettings(
  sessionId: string,
  enabled = true,
): UseApprovalSettingsResult {
  const [settings, setSettings] = useState<ApprovalSettings>(
    DEFAULT_APPROVAL_SETTINGS,
  )
  const [loaded, setLoaded] = useState(!enabled)
  const activeRef = useRef(sessionId)
  const [reads, setReads] = useState(0)
  const loadedSession = useRef<string | null>(null)
  // A read that crosses a change made here can answer with what was before it.
  const changes = useRef({ begun: 0, open: 0, owesRead: false })
  const change = useCallback(async (write: () => Promise<ApprovalSettings>) => {
    const now = changes.current
    now.begun++
    now.open++
    try {
      return await write()
    } finally {
      now.open--
      if (now.open === 0 && now.owesRead) {
        now.owesRead = false
        setReads((n) => n + 1)
      }
    }
  }, [])
  useEffect(() => {
    if (enabled) return onEngineReturned(() => setReads((n) => n + 1))
  }, [enabled])

  useEffect(() => {
    activeRef.current = sessionId
    if (!enabled) {
      loadedSession.current = null
      setSettings(DEFAULT_APPROVAL_SETTINGS)
      setLoaded(true)
      return
    }
    void reads
    // A refresh must not seed the session again.
    const refresh = loadedSession.current === sessionId
    if (!refresh) {
      loadedSession.current = null
      setLoaded(false)
    }
    let cancelled = false
    const now = changes.current
    const { begun, open } = now
    void (async () => {
      try {
        const fetched = await getApprovalSettings(sessionId)
        if (cancelled || activeRef.current !== sessionId) return
        if (refresh && (open > 0 || now.begun !== begun)) {
          if (now.open > 0) now.owesRead = true
          else setReads((n) => n + 1)
          return
        }
        // First-touch initialization: when the backend has no persisted
        // settings for this session (mode_set_at === 0), seed both the
        // user-level default mode AND the user-level allowlist from
        // localStorage. Applies to NEW conversations only — existing
        // sessions return a non-zero mode_set_at and skip this branch
        // entirely so the user's later edits don't retroactively touch
        // conversations already in flight.
        const isFirstTouch = !refresh && fetched.mode_set_at === 0
        if (isFirstTouch) {
          let next = fetched
          try {
            const deployment = await loadApprovalGateDefaults()
            if (cancelled) return
            if (deployment.defaultMode !== 'manual') {
              next = await setApprovalMode(sessionId, deployment.defaultMode)
              if (cancelled || activeRef.current !== sessionId) return
            }
            for (const functionId of deployment.allowlist) {
              next = await rpcAddAlwaysAllow(sessionId, functionId)
              if (cancelled || activeRef.current !== sessionId) return
            }
          } catch (err) {
            console.error(
              '[approval-settings] deployment defaults unavailable; seeding manual mode',
              err,
            )
          }
          setSettings(next)
        } else {
          setSettings(fetched)
        }
        loadedSession.current = sessionId
        setLoaded(true)
      } catch (err) {
        if (cancelled) return
        // Never asked, or the answer is lost and the connection is back.
        if (isConnectionLost(err)) setReads((n) => n + 1)
        if (refresh || isNotConnected(err) || isConnectionLost(err)) return
        console.error(
          '[approval-settings] load failed — is approval-gate running with the new handlers? mode picker will default to "manual" and writes will fail.',
          err,
        )
        setSettings(DEFAULT_APPROVAL_SETTINGS)
        setLoaded(true)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [sessionId, enabled, reads])

  const setMode = useCallback(
    async (mode: PermissionMode) => {
      // Optimistic — flip the UI now so the click feels responsive even
      // when the backend round-trip is slow. Revert on failure.
      let previous: ApprovalSettings | null = null
      setSettings((s) => {
        previous = s
        return { ...s, mode, mode_set_at: Date.now() }
      })
      try {
        const next = await change(() => setApprovalMode(sessionId, mode))
        if (activeRef.current === sessionId) setSettings(next)
      } catch (err) {
        console.error('[approval-settings] set_mode failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
      }
    },
    [sessionId, change],
  )

  const addAlwaysAllow = useCallback(
    async (functionId: string) => {
      let previous: ApprovalSettings | null = null
      setSettings((s) => {
        previous = s
        if (s.always_allow.some((e) => e.function_id === functionId)) return s
        return {
          ...s,
          always_allow: [
            ...s.always_allow,
            {
              function_id: functionId,
              granted_at: Date.now(),
              granted_by: 'user_click',
            },
          ],
        }
      })
      try {
        const next = await change(() =>
          rpcAddAlwaysAllow(sessionId, functionId),
        )
        if (activeRef.current === sessionId) setSettings(next)
      } catch (err) {
        console.error('[approval-settings] add_always_allow failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
      }
    },
    [sessionId, change],
  )

  const removeAlwaysAllow = useCallback(
    async (functionId: string) => {
      let previous: ApprovalSettings | null = null
      setSettings((s) => {
        previous = s
        return {
          ...s,
          always_allow: s.always_allow.filter(
            (e) => e.function_id !== functionId,
          ),
        }
      })
      try {
        const next = await change(() =>
          rpcRemoveAlwaysAllow(sessionId, functionId),
        )
        if (activeRef.current === sessionId) setSettings(next)
      } catch (err) {
        console.error('[approval-settings] remove_always_allow failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
      }
    },
    [sessionId, change],
  )

  const approveAlways = useCallback(
    async (functionId: string, namespace?: string) => {
      let previous: ApprovalSettings | null = null
      setSettings((s) => {
        previous = s
        if (
          s.approved_always.some(
            (e) =>
              (e.namespace ?? null) === (namespace ?? null) &&
              e.function_id === functionId,
          )
        )
          return s
        return {
          ...s,
          approved_always: [
            ...s.approved_always,
            {
              ...(namespace !== undefined ? { namespace } : {}),
              function_id: functionId,
              granted_at: Date.now(),
              granted_by: 'user_click',
            },
          ],
        }
      })
      try {
        const next = await change(() =>
          rpcApproveAlways(sessionId, functionId, namespace),
        )
        if (activeRef.current === sessionId) setSettings(next)
      } catch (err) {
        console.error('[approval-settings] approve_always failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
        throw err
      }
    },
    [sessionId, change],
  )

  return {
    settings,
    loaded,
    setMode,
    addAlwaysAllow,
    removeAlwaysAllow,
    approveAlways,
  }
}
