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
import { errText, isUnanswered } from '@/lib/errors'

/** The waits between reads the gate did not answer; the last one repeats. */
const RETRY_MS = [1_000, 2_000, 5_000, 10_000]
/** A change without an answer can still be stored: the mode is read this often
    for this long, and then until a read is answered. */
const WATCH_EVERY_MS = 10_000
const WATCH_FOR_MS = 5 * 60_000

/** Until when, by session: a chat closed and opened again is still watched.
    `asked` is the mode that may still come, until something is known of it. */
const watched = new Map<
  string,
  { until: number; asked: PermissionMode | null }
>()

/** Reads the gate once. While it doesn't answer, what may still come is watched
    for longer: a gate that hung works off what it was asked meanwhile. */
async function askGate(sessionId: string): Promise<ApprovalSettings> {
  const mayCome = watched.get(sessionId)
  const isWatched = mayCome && Date.now() < mayCome.until
  try {
    return await getApprovalSettings(sessionId)
  } catch (err) {
    if (isWatched) mayCome.until = Date.now() + WATCH_FOR_MS
    throw err
  }
}

/** What the gate answers to a change of a list. Its mode can be from before a
    pick that was made meanwhile, so it only raises a doubt (`takeLists`). */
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
 * that fails is repeated, and a mode that was not set is read again.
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
  /** Counts up to start a watch: which pick holds in the end isn't known. */
  const [watches, setWatches] = useState(0)
  /** A mode was heard that isn't the one that shows: one read settles it. */
  const doubtRef = useRef(false)
  const shownRef = useRef(settings.mode)
  shownRef.current = settings.mode

  /** The settings once the gate answers; null when nobody waits any more. */
  const readUntilAnswered = useCallback(
    async (isWanted: () => boolean): Promise<ApprovalSettings | null> => {
      for (let tries = 0; isWanted(); tries += 1) {
        try {
          const read = await askGate(sessionId)
          return isWanted() ? read : null
        } catch (err) {
          if (tries === 0)
            console.error('[approval-settings] read failed, trying again', err)
          await wait(retryAfter(tries))
        }
      }
      return null
    },
    [sessionId],
  )

  // Not when the gate was away for a moment: what was said still counts.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each session has its own
  useEffect(() => setModeNotice(null), [sessionId])

  useEffect(() => {
    setLoaded(false)
    readRef.current = false
    if (!enabled) {
      setSettings(DEFAULT_APPROVAL_SETTINGS)
      return
    }
    activeRef.current = sessionId
    let cancelled = false
    const load = async (tries: number) => {
      try {
        const fetched = await askGate(sessionId)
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
        // What is still true of a line from before the gate was away.
        const mayCome = watched.get(sessionId)
        if (mayCome?.asked === fetched.mode) mayCome.asked = null
        const asked =
          mayCome && Date.now() < mayCome.until ? mayCome.asked : null
        setModeNotice((n) => {
          if (n?.kind === 'refused') return n
          if (asked) return { kind: 'unanswered', asked }
          return n?.kind === 'late' && n.mode === fetched.mode ? n : null
        })
        readRef.current = true
        setLoaded(true)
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
      activeRef.current = ''
    }
  }, [sessionId, enabled])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `watches` starts it anew
  useEffect(() => {
    if (!enabled) return
    let stopped = false
    let answered = true
    const goesOn = () =>
      !stopped &&
      (!answered ||
        doubtRef.current ||
        Date.now() < (watched.get(sessionId)?.until ?? 0))
    void (async () => {
      if (!goesOn()) return
      while (goesOn()) {
        await wait(WATCH_EVERY_MS)
        if (stopped) return
        // The first read, or a pick on its way, brings its own outcome.
        if (!readRef.current || pendingRef.current > 0) continue
        const pick = picksRef.current
        const read = await askGate(sessionId).catch(() => null)
        if (stopped) return
        if (picksRef.current !== pick) continue
        answered = read !== null
        setLoaded(answered)
        if (!read) continue
        doubtRef.current = false
        const mayCome = watched.get(sessionId)
        if (mayCome?.asked === read.mode) mayCome.asked = null
        if (!mayCome?.asked)
          setModeNotice((n) => (n?.kind === 'unanswered' ? null : n))
        if (read.mode !== shownRef.current)
          setModeNotice({ kind: 'late', mode: read.mode })
        setSettings(read)
      }
      if (stopped) return
      watched.delete(sessionId)
      setModeNotice((n) => (n?.kind === 'unanswered' ? null : n))
    })()
    return () => {
      stopped = true
    }
  }, [sessionId, enabled, watches])

  const setMode = useCallback(
    async (mode: PermissionMode) => {
      const pick = ++picksRef.current
      const isLast = () =>
        activeRef.current === sessionId && picksRef.current === pick
      // Noted before it is asked for: a chat opened again meanwhile doesn't
      // hear the answer, and watches. An answer heard here ends that.
      const before = watched.get(sessionId)
      const mine: { until: number; asked: PermissionMode | null } = {
        until: Date.now() + WATCH_FOR_MS,
        asked: mode,
      }
      watched.set(sessionId, mine)
      const putBack = () => {
        if (before) watched.set(sessionId, before)
        else watched.delete(sessionId)
      }
      pendingRef.current += 1
      setModeNotice(null)
      // Optimistic — flip the UI now so the click feels responsive even
      // when the backend round-trip is slow.
      setSettings((s) => ({ ...s, mode, mode_set_at: Date.now() }))
      try {
        const next = await setApprovalMode(sessionId, mode)
        mine.asked = null
        if (!isLast()) {
          // Stored after a later pick, it may be the one that holds.
          setWatches((n) => n + 1)
          return
        }
        putBack()
        setModeNotice(null)
        setSettings(next)
        // An earlier pick that failed may still be waiting for its read.
        setLoaded(true)
      } catch (err) {
        console.error('[approval-settings] set_mode failed', err)
        const lost = isUnanswered(err)
        if (lost) setWatches((n) => n + 1)
        else mine.asked = null
        if (!isLast()) return
        if (!lost) {
          putBack()
          setModeNotice({ kind: 'refused', reason: errText(err) })
        }
        // Which mode holds is the gate's to say, not what was shown before.
        setLoaded(false)
        const held = await readUntilAnswered(isLast)
        if (!held) return
        setSettings(held)
        setLoaded(true)
        if (held.mode === mode) {
          mine.asked = null
          setModeNotice(null)
        }
        if (!mine.asked) return
        // From now: the answer, or this read, can have taken long.
        mine.until = Date.now() + WATCH_FOR_MS
        watched.set(sessionId, mine)
        setWatches((n) => n + 1)
        setModeNotice({ kind: 'unanswered', asked: mode })
      } finally {
        pendingRef.current -= 1
      }
    },
    [sessionId, readUntilAnswered],
  )

  const dismissModeNotice = useCallback(() => setModeNotice(null), [])

  const takeLists = useCallback((next: ApprovalSettings) => {
    setSettings(butTheMode(next))
    if (next.mode === shownRef.current) return
    doubtRef.current = true
    setWatches((n) => n + 1)
  }, [])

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
