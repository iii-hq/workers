import { useCallback, useEffect, useRef, useState } from 'react'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  DEFAULT_APPROVAL_SETTINGS,
  getApprovalSettings,
  MODE_TIMEOUT_MS,
  type PermissionMode,
  addAlwaysAllow as rpcAddAlwaysAllow,
  approveAlways as rpcApproveAlways,
  removeAlwaysAllow as rpcRemoveAlwaysAllow,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import { errText } from '@/lib/errors'

/**
 * The last change of the mode out of each chat, by session; none once the gate
 * answered it, which gives what it was refused with, or null. It belongs to
 * the chat and not to a view of it: who leaves the chat and comes back while
 * one is out has their next change behind it all the same.
 */
const tails = new Map<string, Promise<unknown>>()

/** What the chat's last change was refused with, or null, once none is out. */
async function drained(sessionId: string): Promise<unknown> {
  let refusal: unknown = null
  for (let tail = tails.get(sessionId); tail; tail = tails.get(sessionId))
    refusal = await tail
  return refusal
}

/**
 * Settles once no change of the chat's mode is out, also one made meanwhile;
 * rejects when the last one was refused. Null with none out.
 */
export function modeChanges(sessionId: string): Promise<void> | null {
  if (!tails.has(sessionId)) return null
  return drained(sessionId).then((refusal) => {
    if (refusal !== null) throw refusal
  })
}

interface UseApprovalSettingsResult {
  settings: ApprovalSettings
  loaded: boolean
  /** Why the last change of the mode was not made; null once another is tried. */
  modeError: string | null
  /** Closes what `modeError` says. */
  dismissModeError(): void
  /** Why this console may not change the mode; null when it may. */
  lockedReason: string | null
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
 * are logged, and the user-facing fallback is the prompt still appearing
 * (Manual mode default). A refused mode also goes to `modeError`: the picker
 * goes back to the mode that still holds, and the person is told why.
 * `approveAlways` rejects as well: the call it was given for keeps waiting, and
 * its card says why.
 */
export function useApprovalSettings(
  sessionId: string,
  enabled = true,
): UseApprovalSettingsResult {
  const [settings, setSettings] = useState<ApprovalSettings>(
    DEFAULT_APPROVAL_SETTINGS,
  )
  const [loaded, setLoaded] = useState(!enabled)
  const [modeError, setModeError] = useState<string | null>(null)
  const [lockedReason, setLockedReason] = useState<string | null>(null)
  const activeRef = useRef(sessionId)
  /** Counts the changes of the mode: only the last one's answer shows. */
  const changeRef = useRef(0)
  /** The settings the gate last answered with. */
  const heldRef = useRef(DEFAULT_APPROVAL_SETTINGS)

  useEffect(() => {
    activeRef.current = sessionId
    setModeError(null)
    setLockedReason(null)
    if (!enabled) {
      setSettings(DEFAULT_APPROVAL_SETTINGS)
      setLoaded(true)
      return
    }
    setLoaded(false)
    let cancelled = false
    void (async () => {
      try {
        // What another view of the chat still has out counts before the read.
        if (tails.has(sessionId)) await drained(sessionId)
        const read = await getApprovalSettings(sessionId)
        if (cancelled || activeRef.current !== sessionId) return
        const fetched = read.settings
        heldRef.current = fetched
        setLockedReason(read.lockedReason)
        // First-touch initialization: when the backend has no persisted
        // settings for this session (mode_set_at === 0), seed both the
        // user-level default mode AND the user-level allowlist from
        // localStorage. Applies to NEW conversations only — existing
        // sessions return a non-zero mode_set_at and skip this branch
        // entirely so the user's later edits don't retroactively touch
        // conversations already in flight.
        // A console that may not change them shows what the gate applies.
        const isFirstTouch =
          fetched.mode_set_at === 0 && read.lockedReason === null
        if (isFirstTouch) {
          let next = fetched
          try {
            const deployment = await loadApprovalGateDefaults()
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
          heldRef.current = next
          setSettings(next)
        } else {
          setSettings(fetched)
        }
        setLoaded(true)
      } catch (err) {
        if (cancelled) return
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
  }, [sessionId, enabled])

  const setMode = useCallback(
    (mode: PermissionMode) => {
      // Optimistic — flip the UI now so the click feels responsive even
      // when the backend round-trip is slow. Revert on failure.
      const change = ++changeRef.current
      const last = () =>
        activeRef.current === sessionId && changeRef.current === change
      setModeError(null)
      setSettings((s) => ({ ...s, mode, mode_set_at: Date.now() }))
      // One at a time: two at once could reach the gate in the other order,
      // and a read after a refusal could miss one still on its way.
      const before = tails.get(sessionId)
      // What the gate holds, not what was shown before: that can be an
      // earlier change it refused too. Its list of deciders may be new.
      const showHeld = async () => {
        const read = await getApprovalSettings(sessionId, {
          timeoutMs: MODE_TIMEOUT_MS,
        }).catch(() => null)
        if (!last()) return
        if (read) {
          heldRef.current = read.settings
          setLockedReason(read.lockedReason)
        }
        setSettings(heldRef.current)
      }
      const make = async (): Promise<unknown> => {
        await before
        // A later one is out already, from here or another view of the chat:
        // this one would only hold until that one comes.
        if (before && tails.get(sessionId) !== tail) return null
        try {
          const next = await setApprovalMode(sessionId, mode)
          if (activeRef.current === sessionId) heldRef.current = next
          if (last()) setSettings(next)
          return null
        } catch (err) {
          console.error('[approval-settings] set_mode failed', err)
          // A later change shows its own answer.
          if (last()) {
            await showHeld()
            if (last()) setModeError(errText(err))
          }
          return err
        }
      }
      const tail = make()
      tails.set(sessionId, tail)
      return tail.then(async () => {
        if (tails.get(sessionId) === tail) {
          tails.delete(sessionId)
          return
        }
        // Another view of the chat made a later one: this one shows that.
        if (!last()) return
        await drained(sessionId)
        await showHeld()
      })
    },
    [sessionId],
  )

  const dismissModeError = useCallback(() => setModeError(null), [])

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
        const next = await rpcAddAlwaysAllow(sessionId, functionId)
        if (activeRef.current === sessionId) {
          heldRef.current = next
          setSettings(next)
        }
      } catch (err) {
        console.error('[approval-settings] add_always_allow failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
      }
    },
    [sessionId],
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
        const next = await rpcRemoveAlwaysAllow(sessionId, functionId)
        if (activeRef.current === sessionId) {
          heldRef.current = next
          setSettings(next)
        }
      } catch (err) {
        console.error('[approval-settings] remove_always_allow failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
      }
    },
    [sessionId],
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
        const next = await rpcApproveAlways(sessionId, functionId, namespace)
        if (activeRef.current === sessionId) {
          heldRef.current = next
          setSettings(next)
        }
      } catch (err) {
        console.error('[approval-settings] approve_always failed', err)
        if (activeRef.current === sessionId && previous) {
          setSettings(previous)
        }
        throw err
      }
    },
    [sessionId],
  )

  return {
    settings,
    loaded,
    modeError,
    dismissModeError,
    lockedReason,
    setMode,
    addAlwaysAllow,
    removeAlwaysAllow,
    approveAlways,
  }
}
