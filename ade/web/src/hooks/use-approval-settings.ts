import { useCallback, useEffect, useRef, useState } from 'react'
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  DEFAULT_APPROVAL_SETTINGS,
  getApprovalSettings,
  onApprovalSettingsChanged,
  type PermissionMode,
  addAlwaysAllow as rpcAddAlwaysAllow,
  approveAlways as rpcApproveAlways,
  removeAlwaysAllow as rpcRemoveAlwaysAllow,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import { errText, isUnanswered } from '@/lib/errors'

/** The waits between reads the gate did not answer; the last one repeats. */
const RETRY_MS = [1_000, 2_000, 5_000, 10_000]

/** What the gate answers to a change of a list. Its mode can be from before a
    pick that was made meanwhile, or written over it by an older gate. */
const butTheMode =
  (next: ApprovalSettings) =>
  (s: ApprovalSettings): ApprovalSettings => ({
    ...next,
    mode: s.mode,
    mode_set_at: s.mode_set_at,
  })

const retryAfter = (tries: number) =>
  RETRY_MS[Math.min(tries, RETRY_MS.length - 1)]

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** What became of the last pick, when it did not simply take effect. */
export type ModeNotice =
  | { kind: 'refused'; reason: string }
  | { kind: 'unanswered'; asked: PermissionMode }
  | { kind: 'late'; mode: PermissionMode }

interface UseApprovalSettingsResult {
  settings: ApprovalSettings
  /** False until the gate has said which mode holds: show none then. */
  loaded: boolean
  /** Speaks of the mode that shows: only for show while `loaded`. */
  modeNotice: ModeNotice | null
  dismissModeNotice(): void
  setMode(mode: PermissionMode): Promise<void>
  addAlwaysAllow(functionId: string): Promise<void>
  removeAlwaysAllow(functionId: string): Promise<void>
  approveAlways(functionId: string, namespace?: string): Promise<void>
}

/**
 * Per-conversation approval settings hook. Loads on mount and on session
 * change; mutators write through to the backend and refresh local state.
 *
 * Each mutator returns a Promise so callers can chain UI feedback. Errors are
 * logged. No mode counts as known (`loaded`) until the gate has answered: a read
 * that fails is repeated, and what holds is read again when a mode was not set
 * and whenever the gate says that the settings changed, by whomever.
 * `approveAlways` also rejects so the card can say why the call still waits.
 */
export function useApprovalSettings(
  sessionId: string,
  enabled = true,
): UseApprovalSettingsResult {
  const [settings, setSettings] = useState<ApprovalSettings>(
    DEFAULT_APPROVAL_SETTINGS,
  )
  const [loaded, setLoaded] = useState(false)
  const [modeNotice, setModeNotice] = useState<ModeNotice | null>(null)
  /** The chat whose answers count; empty while it is closed or disabled. */
  const activeRef = useRef('')
  /** The gate has answered in this chat, so what shows was its word once. */
  const readRef = useRef(false)
  /** Counts the picks: only the last one's outcome shows. */
  const picksRef = useRef(0)
  /** Picks whose outcome is not known yet. */
  const pendingRef = useRef(0)
  /** Something changed while the first read or a pick was on its way. */
  const staleRef = useRef(false)
  /** Counts the reads for a change: only the last one's answer shows. */
  const refreshRef = useRef(0)
  const shownRef = useRef(settings.mode)
  shownRef.current = settings.mode

  /** The settings once the gate answers; null when nobody waits any more. */
  const readUntilAnswered = useCallback(
    async (isWanted: () => boolean): Promise<ApprovalSettings | null> => {
      for (let tries = 0; isWanted(); tries += 1) {
        try {
          const read = await getApprovalSettings(sessionId)
          return isWanted() ? read : null
        } catch (err) {
          if (tries === 0)
            console.error('[approval-settings] read failed, trying again', err)
          if (isWanted()) setLoaded(false)
          await wait(retryAfter(tries))
        }
      }
      return null
    },
    [sessionId],
  )

  /** Reads what holds after a change, once the first read and the picks on
      their way are done. */
  const refresh = useCallback(async () => {
    if (!readRef.current || pendingRef.current > 0) {
      staleRef.current = true
      return
    }
    staleRef.current = false
    const mine = ++refreshRef.current
    const pick = picksRef.current
    const read = await readUntilAnswered(
      () =>
        activeRef.current === sessionId &&
        refreshRef.current === mine &&
        picksRef.current === pick,
    )
    if (!read) return
    if (read.mode !== shownRef.current)
      setModeNotice({ kind: 'late', mode: read.mode })
    setSettings(read)
    setLoaded(true)
  }, [sessionId, readUntilAnswered])

  // Not when the gate was away for a moment: what was said still counts.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each session has its own
  useEffect(() => setModeNotice(null), [sessionId])

  useEffect(() => {
    setLoaded(false)
    readRef.current = false
    staleRef.current = false
    if (!enabled) {
      setSettings(DEFAULT_APPROVAL_SETTINGS)
      return
    }
    activeRef.current = sessionId
    let cancelled = false
    let unsubscribe: (() => void) | undefined
    const load = async (tries: number) => {
      try {
        // Events are not replayed. Subscribe before the first read and keep
        // the observer while retrying a read the gate did not answer.
        if (!unsubscribe) {
          unsubscribe = await onApprovalSettingsChanged(sessionId, () => {
            if (!cancelled) void refresh()
          })
          if (cancelled) {
            unsubscribe()
            return
          }
        }
        const fetched = await getApprovalSettings(sessionId)
        if (cancelled || activeRef.current !== sessionId) return
        // First-touch initialization: when the backend has no persisted
        // settings for this session (mode_set_at === 0), seed both the
        // user-level default mode AND the user-level allowlist from
        // localStorage. Applies to NEW conversations only — existing
        // sessions return a non-zero mode_set_at and skip this branch
        // entirely so the user's later edits don't retroactively touch
        // conversations already in flight.
        const isFirstTouch = fetched.mode_set_at === 0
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
          setSettings(next)
        } else {
          setSettings(fetched)
        }
        // What is still true of a line from before the gate was away. A change
        // it had not confirmed then is lost with it.
        setModeNotice((n) =>
          n?.kind === 'refused' ||
          (n?.kind === 'late' && n.mode === fetched.mode)
            ? n
            : null,
        )
        readRef.current = true
        setLoaded(true)
        if (staleRef.current) void refresh()
      } catch (err) {
        if (cancelled) return
        if (tries === 0)
          console.error('[approval-settings] load failed, trying again', err)
        await wait(retryAfter(tries))
        if (!cancelled) void load(tries + 1)
      }
    }
    void load(0)
    return () => {
      cancelled = true
      unsubscribe?.()
      activeRef.current = ''
      // A read still waiting to be repeated is not for the next time.
      refreshRef.current += 1
    }
  }, [sessionId, enabled, refresh])

  const setMode = useCallback(
    async (mode: PermissionMode) => {
      const pick = ++picksRef.current
      const isLast = () =>
        activeRef.current === sessionId && picksRef.current === pick
      pendingRef.current += 1
      setModeNotice(null)
      // Optimistic — flip the UI now so the click feels responsive even
      // when the backend round-trip is slow.
      setSettings((s) => ({ ...s, mode, mode_set_at: Date.now() }))
      try {
        const next = await setApprovalMode(sessionId, mode)
        if (!isLast()) {
          // Stored after a later pick, it may be the one that holds.
          staleRef.current = true
          return
        }
        setModeNotice(null)
        setSettings(next)
        // An earlier pick that failed may still be waiting for its read.
        setLoaded(true)
      } catch (err) {
        console.error('[approval-settings] set_mode failed', err)
        const lost = isUnanswered(err)
        if (!isLast()) {
          staleRef.current = true
          return
        }
        if (!lost) setModeNotice({ kind: 'refused', reason: errText(err) })
        // Which mode holds is the gate's to say, not what was shown before.
        setLoaded(false)
        const held = await readUntilAnswered(isLast)
        if (!held) return
        setSettings(held)
        setLoaded(true)
        if (held.mode === mode) setModeNotice(null)
        else if (lost) setModeNotice({ kind: 'unanswered', asked: mode })
      } finally {
        pendingRef.current -= 1
        if (staleRef.current && activeRef.current === sessionId) void refresh()
      }
    },
    [sessionId, readUntilAnswered, refresh],
  )

  const dismissModeNotice = useCallback(() => setModeNotice(null), [])

  const takeLists = useCallback(
    (next: ApprovalSettings) => {
      setSettings(butTheMode(next))
      // An older gate says nothing when settings change, so another mode here
      // is reason enough to ask.
      if (next.mode !== shownRef.current) void refresh()
    },
    [refresh],
  )

  const addAlwaysAllow = useCallback(
    async (functionId: string) => {
      let previous: ApprovalSettings['always_allow'] | null = null
      setSettings((s) => {
        previous = s.always_allow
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
        if (activeRef.current === sessionId) takeLists(next)
      } catch (err) {
        console.error('[approval-settings] add_always_allow failed', err)
        const list = previous
        if (activeRef.current === sessionId && list) {
          setSettings((s) => ({ ...s, always_allow: list }))
        }
      }
    },
    [sessionId, takeLists],
  )

  const removeAlwaysAllow = useCallback(
    async (functionId: string) => {
      let previous: ApprovalSettings['always_allow'] | null = null
      setSettings((s) => {
        previous = s.always_allow
        return {
          ...s,
          always_allow: s.always_allow.filter(
            (e) => e.function_id !== functionId,
          ),
        }
      })
      try {
        const next = await rpcRemoveAlwaysAllow(sessionId, functionId)
        if (activeRef.current === sessionId) takeLists(next)
      } catch (err) {
        console.error('[approval-settings] remove_always_allow failed', err)
        const list = previous
        if (activeRef.current === sessionId && list) {
          setSettings((s) => ({ ...s, always_allow: list }))
        }
      }
    },
    [sessionId, takeLists],
  )

  const approveAlways = useCallback(
    async (functionId: string, namespace?: string) => {
      let previous: ApprovalSettings['approved_always'] | null = null
      setSettings((s) => {
        previous = s.approved_always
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
        if (activeRef.current === sessionId) takeLists(next)
      } catch (err) {
        console.error('[approval-settings] approve_always failed', err)
        const list = previous
        if (activeRef.current === sessionId && list) {
          setSettings((s) => ({ ...s, approved_always: list }))
        }
        throw err
      }
    },
    [sessionId, takeLists],
  )

  return {
    settings,
    loaded,
    modeNotice,
    dismissModeNotice,
    setMode,
    addAlwaysAllow,
    removeAlwaysAllow,
    approveAlways,
  }
}
