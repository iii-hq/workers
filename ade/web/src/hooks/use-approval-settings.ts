import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
} from 'react'
import {
  ApprovalGateGone,
  approvalModeSettled,
  approvalStateOf,
  changeAllowlist,
  dismissRefusedPick,
  GATE_ANSWERS_MS,
  inTime,
  pickApprovalMode,
  watchApprovalState,
} from '@/lib/approval-mode'
import {
  type AlwaysAllowEntry,
  type ApprovalSettings,
  type PermissionMode,
  addAlwaysAllow as rpcAddAlwaysAllow,
  approveAlways as rpcApproveAlways,
  removeAlwaysAllow as rpcRemoveAlwaysAllow,
} from '@/lib/backend/approval-settings'
import type { GateThere } from './use-approval-gate-status'

interface UseApprovalSettingsResult {
  settings: ApprovalSettings
  /** The mode the gate has, or the one just picked; absent while nobody
      knows it. */
  mode: PermissionMode | undefined
  /** It is being read right now. */
  loading: boolean
  /** What a message waits for (`approvalModeSettled`); null when nothing. */
  settled(): Promise<void> | null
  setMode(mode: PermissionMode): Promise<void>
  /** Why the last pick was not taken, once another mode is known to hold. */
  refused: string | undefined
  dismissRefused(): void
  addAlwaysAllow(functionId: string): Promise<void>
  removeAlwaysAllow(functionId: string): Promise<void>
  approveAlways(functionId: string, namespace?: string): Promise<void>
}

const byPerson = (
  functionId: string,
  namespace?: string,
): AlwaysAllowEntry => ({
  ...(namespace !== undefined ? { namespace } : {}),
  function_id: functionId,
  granted_at: Date.now(),
  granted_by: 'user_click',
})

/**
 * The chat's permission mode and allowlist (`lib/approval-mode`). `enabled` is
 * false on an engine without the approval gate: then there is no mode, and
 * nothing to wait for. Right after the page loads nobody knows that yet, so a
 * message asks `gateThere`.
 *
 * Each change shows at once. One the gate does not take is logged, and what
 * the gate has is read again.
 */
export function useApprovalSettings(
  sessionId: string,
  enabled = true,
  gateThere?: GateThere,
): UseApprovalSettingsResult {
  const watch = useCallback(
    (viewer: () => void) =>
      enabled ? watchApprovalState(sessionId, viewer) : () => {},
    [sessionId, enabled],
  )
  const read = () => approvalStateOf(sessionId)
  const { settings, status, refused } = useSyncExternalStore(watch, read, read)

  // Whoever waits when the gate goes away does not send: the mode was never
  // confirmed. Only what is sent after that goes as on an engine without one.
  const waiting = useRef(new Set<(why: Error) => void>())
  // Not before it was there: a message sent as the view opens waits already.
  const was = useRef(false)
  useEffect(() => {
    const left = was.current && !enabled
    was.current = enabled
    if (!left) return
    for (const refuse of waiting.current) refuse(new ApprovalGateGone())
    waiting.current.clear()
  }, [enabled])
  // A send that began before the gate was known may ask only after.
  const enabledNow = useRef(enabled)
  enabledNow.current = enabled
  const settled = useCallback((): Promise<void> | null => {
    const mode = (): Promise<void> | null => {
      const held = approvalModeSettled(sessionId)
      if (!held) return null
      return new Promise((resolve, reject) => {
        waiting.current.add(reject)
        held.then(resolve, reject).finally(() => waiting.current.delete(reject))
      })
    }
    const there = enabledNow.current || (gateThere?.() ?? false)
    if (typeof there === 'boolean') return there ? mode() : null
    return inTime(
      there,
      GATE_ANSWERS_MS,
      'the engine did not say whether there is an approval gate',
    ).then((yes) => (yes ? (mode() ?? undefined) : undefined))
  }, [sessionId, gateThere])

  const changes = useMemo(
    () => ({
      setMode: (mode: PermissionMode) =>
        pickApprovalMode(sessionId, mode).catch(() => {}),
      dismissRefused: () => dismissRefusedPick(sessionId),
      addAlwaysAllow: (functionId: string) =>
        changeAllowlist(
          sessionId,
          (s) =>
            s.always_allow.some((e) => e.function_id === functionId)
              ? s
              : {
                  ...s,
                  always_allow: [...s.always_allow, byPerson(functionId)],
                },
          () => rpcAddAlwaysAllow(sessionId, functionId),
        ),
      removeAlwaysAllow: (functionId: string) =>
        changeAllowlist(
          sessionId,
          (s) => ({
            ...s,
            always_allow: s.always_allow.filter(
              (e) => e.function_id !== functionId,
            ),
          }),
          () => rpcRemoveAlwaysAllow(sessionId, functionId),
        ),
      approveAlways: (functionId: string, namespace?: string) =>
        changeAllowlist(
          sessionId,
          (s) =>
            s.approved_always.some(
              (e) =>
                (e.namespace ?? null) === (namespace ?? null) &&
                e.function_id === functionId,
            )
              ? s
              : {
                  ...s,
                  approved_always: [
                    ...s.approved_always,
                    byPerson(functionId, namespace),
                  ],
                },
          () => rpcApproveAlways(sessionId, functionId, namespace),
        ),
    }),
    [sessionId],
  )

  const known = enabled && status === 'known'
  return {
    settings,
    mode: known ? settings.mode : undefined,
    refused:
      known && refused && refused.mode !== settings.mode
        ? refused.reason
        : undefined,
    loading: enabled && status === 'reading',
    settled,
    ...changes,
  }
}
