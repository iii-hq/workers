/**
 * RPC adapters for the per-session approval settings (`approval::*`
 * functions on the standalone approval-gate worker). These are
 * user-initiated RPCs only — agent function calls cannot reach them
 * (the gate hard-denies approval::* function ids).
 */

import { getIiiClient } from '@/lib/iii-client'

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
  /** The session's own limits do the asking (`approval::let-through`). */
  limits_ask?: boolean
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
    ...(r.limits_ask === true ? { limits_ask: true } : {}),
    mode_set_at: typeof r.mode_set_at === 'number' ? r.mode_set_at : 0,
  }
}

export async function getApprovalSettings(
  sessionId: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::get-settings', {
    session_id: sessionId,
  })
  return coerceSettings(raw)
}

export async function setApprovalMode(
  sessionId: string,
  mode: PermissionMode,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::set-mode', {
    session_id: sessionId,
    mode,
  })
  return coerceSettings(raw)
}

export async function addAlwaysAllow(
  sessionId: string,
  functionId: string,
  namespace?: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::add-always-allow', {
    session_id: sessionId,
    function_id: functionId,
    ...(namespace !== undefined ? { namespace } : {}),
  })
  return coerceSettings(raw)
}

export async function removeAlwaysAllow(
  sessionId: string,
  functionId: string,
  namespace?: string,
): Promise<ApprovalSettings> {
  const client = await getIiiClient()
  const raw = await client.call('approval::remove-always-allow', {
    session_id: sessionId,
    function_id: functionId,
    ...(namespace !== undefined ? { namespace } : {}),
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

const sameGrant = (a: AlwaysAllowEntry, b: AlwaysAllowEntry) =>
  a.function_id === b.function_id &&
  (a.namespace ?? null) === (b.namespace ?? null)

/** A removal that stopped half way. The grant is gone, and what is missing
 *  only makes the gate ask more. */
export class PartialRemoval extends Error {
  constructor(readonly settings: ApprovalSettings | null) {
    super('The grant is gone, but not everything else was put back.')
    this.name = 'PartialRemoval'
  }
}

/**
 * Takes back one "always allow" of a chat, so its function asks again.
 *
 * The gate has no function for that: it can only forget the whole record of a
 * chat (`approval::clear-settings`). So the record is dropped and written again
 * without the grant, in an order that never lets more through than before: the
 * mode is `manual` until everything else is back, and the chat's own mode is
 * the last thing written. Between the first two calls the gate runs on the
 * deployment's defaults, so callers only offer this while the chat is idle.
 *
 * shortcut: the mode's and the grants' own dates are lost, and a second
 * client that writes the same record meanwhile can lose its change; replace
 * with one call when approval-gate has a function that removes one grant.
 */
export async function removeApprovedAlways(
  sessionId: string,
  grant: Pick<AlwaysAllowEntry, 'function_id' | 'namespace'>,
): Promise<ApprovalSettings> {
  const before = await getApprovalSettings(sessionId)
  const target = before.approved_always.find((entry) =>
    sameGrant(entry, grant as AlwaysAllowEntry),
  )
  if (!target) return before
  const client = await getIiiClient()
  await client.call('approval::clear-settings', { session_id: sessionId })
  let now: ApprovalSettings | null = null
  try {
    now = await setApprovalMode(sessionId, 'manual')
    // The new record starts with the deployment's Auto mode list.
    for (const entry of now.always_allow) {
      if (!before.always_allow.some((kept) => sameGrant(kept, entry)))
        now = await removeAlwaysAllow(
          sessionId,
          entry.function_id,
          entry.namespace,
        )
    }
    for (const entry of before.always_allow) {
      if (!now.always_allow.some((kept) => sameGrant(kept, entry)))
        now = await addAlwaysAllow(
          sessionId,
          entry.function_id,
          entry.namespace,
        )
    }
    for (const entry of before.approved_always) {
      if (entry !== target)
        now = await approveAlways(sessionId, entry.function_id, entry.namespace)
    }
    if (before.limits_ask)
      now = coerceSettings(
        await client.call('approval::let-through', {
          session_id: sessionId,
          limits: true,
        }),
      )
    if (before.mode !== 'manual')
      now = await setApprovalMode(sessionId, before.mode)
    return now
  } catch {
    throw new PartialRemoval(
      await getApprovalSettings(sessionId).catch(() => now),
    )
  }
}
