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
  const [loaded, showLoaded] = useState(!enabled)
  const isLoaded = useRef(!enabled)
  const setLoaded = useCallback((now: boolean) => {
    isLoaded.current = now
    showLoaded(now)
  }, [])
  const activeRef = useRef(sessionId)
  const [reads, setReads] = useState(0)
  const retryDefaults = useRef(false)
  const loadedSession = useRef<string | null>(null)
  // A read that crosses a change made here can answer with what was before it.
  const changes = useRef({ begun: 0, open: 0, owesRead: false })
  /** The defaults being written right now. The gate writes the whole record each
   *  time, so what the person picks waits for that: the last one counts. */
  const seeding = useRef<Promise<unknown>>(Promise.resolve())
  const change = useCallback(async (write: () => Promise<ApprovalSettings>) => {
    const now = changes.current
    retryDefaults.current = false
    // It ends a first read that is still under way: another one finishes it.
    if (!isLoaded.current) {
      loadedSession.current = activeRef.current
      now.owesRead = true
    }
    now.begun++
    now.open++
    try {
      await seeding.current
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
    // Only an unfinished lookup can make a refresh eligible to seed.
    const refresh = loadedSession.current === sessionId
    if (!refresh) {
      retryDefaults.current = false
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
        if (open > 0 || now.begun !== begun) {
          if (now.open > 0) now.owesRead = true
          else setReads((n) => n + 1)
          return
        }
        // A stored chat can have a zero timestamp after an allowlist edit.
        const untouched = (value: ApprovalSettings) =>
          value.source === 'defaults' && value.mode_set_at === 0
        const first = !refresh || retryDefaults.current
        retryDefaults.current = false
        if (first && untouched(fetched)) {
          let next = fetched
          let hasBegun = false
          const seed = (write: Promise<ApprovalSettings>) => {
            hasBegun = true
            seeding.current = write.catch(() => undefined)
            return write
          }
          retryDefaults.current = true
          try {
            const deployment = await loadApprovalGateDefaults()
            if (cancelled || now.begun !== begun) return
            next = await getApprovalSettings(sessionId)
            if (cancelled || now.begun !== begun) return
            retryDefaults.current = false
            if (untouched(next)) {
              // Never replay a write whose answer may have been lost.
              loadedSession.current = sessionId
              if (deployment.defaultMode !== 'manual') {
                next = await seed(
                  setApprovalMode(sessionId, deployment.defaultMode),
                )
                if (cancelled || now.begun !== begun) return
              }
              for (const functionId of deployment.allowlist) {
                next = await seed(rpcAddAlwaysAllow(sessionId, functionId))
                if (cancelled || now.begun !== begun) return
              }
            }
          } catch (err) {
            if (cancelled || now.begun !== begun) return
            console.error('[approval-settings] initialization failed', err)
            if (hasBegun) {
              // The gate can have taken it: only the answer may be lost.
              const held = await getApprovalSettings(sessionId).catch(
                () => null,
              )
              if (cancelled || now.begun !== begun) return
              next = held ?? next
            }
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
  }, [sessionId, enabled, reads, setLoaded])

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
