/**
 * A profile's run settings (frontmatter `options`) as the composer control
 * reads and writes them: session metadata `profile_args: { <profile id>:
 * { <key>: <value> } }`, where a missing key means Default and `{}` means the
 * person cleared their picks.
 */
import type { ComposerControlProps, Host } from '@iii-dev/console-ui'

export interface ProfileChoice {
  value: string
  label: string
  help?: string
}
export interface ProfileOption {
  key: string
  label: string
  /** What the agent does at Default, shown on the Default row. */
  default_help?: string
  choices: ProfileChoice[]
}
export interface ActiveProfile {
  id: string
  name?: string
  icon?: string
  color?: string
}

/** '#' is outside the value charset, so Default never collides with a choice ('' included). */
export const DEFAULT_PICK = '#default'

type Meta = Readonly<Record<string, unknown>>

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** The chat's profile, a draft's included; the stored `agent_profile` on consoles that predate `agentProfile`. */
export function activeProfile(p: Pick<ComposerControlProps, 'agentProfile' | 'metadata'>): ActiveProfile | null {
  const ap = p.agentProfile ?? p.metadata.agent_profile
  return isRecord(ap) && typeof ap.id === 'string' && ap.id ? (ap as unknown as ActiveProfile) : null
}

/** The declared keys whose stored value is a string and a declared choice. */
export function picksOf(metadata: Meta, profileId: string, options: readonly ProfileOption[]): Record<string, string> {
  const args = metadata.profile_args
  const entry = isRecord(args) && isRecord(args[profileId]) ? args[profileId] : {}
  const out: Record<string, string> = {}
  for (const o of options) {
    const v = entry[o.key]
    if (typeof v === 'string' && o.choices.some((c) => c.value === v)) out[o.key] = v
  }
  return out
}

/** The next `profile_args`: `null` deletes the key and the entry stays, even as `{}`. */
export function withPick(
  metadata: Meta,
  profileId: string,
  key: string,
  value: string | null,
): Record<string, unknown> {
  const all = isRecord(metadata.profile_args) ? metadata.profile_args : {}
  const entry = { ...(isRecord(all[profileId]) ? all[profileId] : {}) }
  if (value === null) delete entry[key]
  else entry[key] = value
  return { ...all, [profileId]: entry }
}

/** The next `profile_args` with this entry reduced to `picksOf`; `null` when absent, not an object, or already clean. */
export function prunedArgs(
  metadata: Meta,
  profileId: string,
  options: readonly ProfileOption[],
): Record<string, unknown> | null {
  const all = metadata.profile_args
  if (!isRecord(all) || !isRecord(all[profileId])) return null
  const picks = picksOf(metadata, profileId, options)
  // picks is a subset of the entry with equal values, so equal sizes mean equal entries.
  if (Object.keys(picks).length === Object.keys(all[profileId]).length) return null
  return { ...all, [profileId]: picks }
}

/**
 * A profile's options from `directory::agents::get`: `[]` when it declares none, `null` on failure
 * (never rejects). Reads of one profile at the same time share a call; a later read asks again, so
 * an edited profile shows.
 */
export function createOptionsLoader(host: Pick<Host, 'iii'>): (profileId: string) => Promise<ProfileOption[] | null> {
  const inFlight = new Map<string, Promise<ProfileOption[] | null>>()
  return (profileId) => {
    let p = inFlight.get(profileId)
    if (!p) {
      p = host.iii
        .call<{ options?: unknown }>('directory::agents::get', { id: profileId })
        .then(
          // shortcut: trusts the server's hard validation of options; parse here if another server serves get
          (out) => (Array.isArray(out?.options) ? (out.options as ProfileOption[]) : []),
          () => null,
        )
        .finally(() => inFlight.delete(profileId))
      inFlight.set(profileId, p)
    }
    return p
  }
}
