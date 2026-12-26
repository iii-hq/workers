/**
 * RPC adapters for the per-session approval settings (`approval::*`
 * functions on the standalone approval-gate worker). These are
 * user-initiated RPCs only — agent function calls cannot reach them
 * (the gate hard-denies approval::* function ids).
 */

import { getIiiClient } from '@/lib/iii-client'
import { startSettingsChangedSubscription } from './approval-events-live'

export type PermissionMode = 'manual' | 'auto' | 'full'

export interface AlwaysAllowEntry {
  /** Namespace the grant covers; absent = the call's implicit namespace. */
  namespace?: string
  function_id: string
  granted_at: number
  granted_by: 'user_click' | 'seed'
}

export interface ApprovalSettings {
  mode: PermissionMode
  always_allow: AlwaysAllowEntry[]
  approved_always: AlwaysAllowEntry[]
  mode_set_at: number
}

export const DEFAULT_APPROVAL_SETTINGS: ApprovalSettings = {
  mode: 'manual',
  always_allow: [],
  approved_always: [],
  mode_set_at: 0,
}

function coerceEntries(raw: unknown): AlwaysAllowEntry[] {
  const list = Array.isArray(raw) ? raw : []
  return list
    .filter(
      (entry): entry is Record<string, unknown> =>
        !!entry && typeof entry === 'object',
    )
    .map(
      (entry): AlwaysAllowEntry => ({
        ...(typeof entry.namespace === 'string' && entry.namespace.length > 0
          ? { namespace: entry.namespace }
          : {}),
        function_id: String(entry.function_id ?? ''),
        granted_at: Number(entry.granted_at ?? 0),
        granted_by: entry.granted_by === 'seed' ? 'seed' : 'user_click',
      }),
    )
    .filter((entry) => entry.function_id.length > 0)
}

function coerceSettings(raw: unknown): ApprovalSettings {
  if (!raw || typeof raw !== 'object') return DEFAULT_APPROVAL_SETTINGS
  // The approval-gate worker wraps the record: mutations return
  // { settings }, get_settings returns { settings, source }.
  const outer = raw as Record<string, unknown>
  const r = (
    outer.settings && typeof outer.settings === 'object'
      ? outer.settings
      : outer
  ) as Record<string, unknown>
  const mode: PermissionMode =
    r.mode === 'auto' || r.mode === 'full' ? r.mode : 'manual'
  return {
    mode,
    always_allow: coerceEntries(r.always_allow),
    approved_always: coerceEntries(r.approved_always),
    mode_set_at: typeof r.mode_set_at === 'number' ? r.mode_set_at : 0,
  }
}

/** A gate that hangs is asked again rather than waited for. */
const READ_TIMEOUT_MS = 10_000
/** Until then the picked mode shows, though nobody knows that it holds. */
const SET_MODE_TIMEOUT_MS = 15_000

export async function getApprovalSettings(
  sessionId: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call(
    'approval::get-settings',
    { session_id: sessionId },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  return coerceSettings(raw)
}

export async function setApprovalMode(
  sessionId: string,
  mode: PermissionMode,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call(
    'approval::set-mode',
    { session_id: sessionId, mode },
    { timeoutMs: SET_MODE_TIMEOUT_MS },
  )
  return coerceSettings(raw)
}

export async function addAlwaysAllow(
  sessionId: string,
  functionId: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::add-always-allow', {
    session_id: sessionId,
    function_id: functionId,
  })
  return coerceSettings(raw)
}

export async function removeAlwaysAllow(
  sessionId: string,
  functionId: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::remove-always-allow', {
    session_id: sessionId,
    function_id: functionId,
  })
  return coerceSettings(raw)
}

export async function approveAlways(
  sessionId: string,
  functionId: string,
  namespace?: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::approve-always', {
    session_id: sessionId,
    function_id: functionId,
    ...(namespace !== undefined ? { namespace } : {}),
  })
  return coerceSettings(raw)
}

export async function clearApprovalSettings(sessionId: string): Promise<void> {
  const client = await getIiiClient()
  await client
    .call('approval::clear-settings', { session_id: sessionId })
    .catch(() => {
      /* best-effort cleanup on conversation deletion */
    })
}

/**
 * Says when a session's settings may have changed: `approval-gate` says so, or
 * the connection is back and what it said meanwhile is lost. An older gate
 * never says so.
 */
export function onApprovalSettingsChanged(
  sessionId: string,
  onChanged: () => void,
): () => void {
  let disposed = false
  let off: (() => void) | null = null
  let offConnection: (() => void) | null = null
  getIiiClient()
    .then((client) => {
      if (disposed) return
      off = startSettingsChangedSubscription(client, sessionId, onChanged)
      offConnection = client.addConnectionStateListener((state) => {
        if (state === 'connected') onChanged()
      })
    })
    .catch(() => {})
  return () => {
    disposed = true
    off?.()
    offConnection?.()
  }
}
