/**
 * The browser's profiles (`browser::profiles::*`): sets of sign-ins of their
 * own. A worker from before there were any has none of these functions; the
 * page then shows nothing of profiles.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { useCallback, useEffect, useState } from 'react'
import { z } from 'zod'
import { type BrowserSessionInfo, tabProfileSchema } from './browser'

export const DEFAULT_PROFILE_ID = 'default'
export const PROFILE_NAME_MAX_LENGTH = 48

const profileSchema = z.object({
  id: z.string(),
  name: z.string(),
  default: z.boolean(),
  /** Whether agents may use it. */
  agents: z.boolean(),
  /** Its open tabs, live or asleep. */
  tabs: z.number(),
})
export type BrowserProfile = z.infer<typeof profileSchema>

const listSchema = z.object({
  profiles: z.array(profileSchema),
  /** How many there may be beside the default one. */
  limit: z.number(),
  /** Why the others are missing, when the worker cannot read its list. */
  error: z.string().optional(),
})
export type BrowserProfileList = z.infer<typeof listSchema>

const removeSchema = z.object({
  removed: z.boolean(),
  name: z.string(),
  tabs: z.array(z.object({ session_id: z.string(), url: z.string(), title: z.string().optional() })),
})
export type ProfileTab = z.infer<typeof removeSchema>['tabs'][number]

export async function listBrowserProfiles(iii: ExtensionIii): Promise<BrowserProfileList> {
  return listSchema.parse(await iii.call<unknown>('browser::profiles::list', {}))
}

export async function createBrowserProfile(iii: ExtensionIii, name: string): Promise<void> {
  await iii.call('browser::profiles::create', { name })
}

export async function renameBrowserProfile(
  iii: ExtensionIii,
  profile: string,
  name: string,
): Promise<void> {
  await iii.call('browser::profiles::rename', { profile, name })
}

const agentsSchema = z.object({ recordings_stopped: z.array(z.string()).optional() })

/** Answers how many recordings stopped because agents may no longer use the
 * profile: any of them may have been an agent's. */
export async function openProfileToAgents(
  iii: ExtensionIii,
  profile: string,
  agents: boolean,
): Promise<number> {
  const answer = await iii.call<unknown>('browser::profiles::set-agents', { profile, agents })
  return agentsSchema.safeParse(answer).data?.recordings_stopped?.length ?? 0
}

/** The open tabs that would close with the profile. */
export async function tabsOfProfile(iii: ExtensionIii, profile: string): Promise<ProfileTab[]> {
  const answer = await iii.call<unknown>('browser::profiles::remove', { profile })
  return removeSchema.parse(answer).tabs
}

export async function removeBrowserProfile(iii: ExtensionIii, profile: string): Promise<void> {
  await iii.call('browser::profiles::remove', { profile, confirm: true })
}

/** "New profile", then "New profile 2": no two have the same name, in any case. */
export function newProfileName(profiles: readonly Pick<BrowserProfile, 'name'>[]): string {
  const taken = new Set(profiles.map((profile) => profile.name.toLowerCase()))
  let name = 'New profile'
  for (let n = 2; taken.has(name.toLowerCase()); n += 1) name = `New profile ${n}`
  return name
}

/** The word on a tab that is not in the default profile. */
export function profileBadge(tab: Pick<BrowserSessionInfo, 'profile'>): string | null {
  return tab.profile ? (tab.profile.name ?? 'Removed profile') : null
}

const sleptSchema = z.object({
  active: z.literal(false),
  profile: tabProfileSchema.optional(),
  asleep_because: z.enum(['make_room', 'crashed']),
})
const goneSchema = z.object({ reason: z.enum(['make_room', 'crashed']) })

/** What the worker did to tabs that nobody left alone, by what became of them:
 * regular ones sleep, incognito ones are gone. */
export interface TabNotices {
  asleep?: string
  gone?: string
}

/** The notice in a `browser::on-session-updated` event; null for any other. */
export function sleepNotice(payload: unknown): TabNotices | null {
  const event = sleptSchema.safeParse(payload)
  if (!event.success) return null
  const { profile, asleep_because: because } = event.data
  const name = profile ? (profile.name ?? 'a removed profile') : 'Default'
  return {
    asleep:
      because === 'make_room'
        ? `The tabs in "${name}" went to sleep: too many profiles were in use at once.`
        : `Chromium crashed for "${name}". Its tabs load again when you open them.`,
  }
}

/** The notice in a `browser::on-session-stopped` event; null for any other.
 * Only incognito tabs close for these reasons. */
export function goneNotice(payload: unknown): TabNotices | null {
  const event = goneSchema.safeParse(payload)
  if (!event.success) return null
  return {
    gone:
      event.data.reason === 'make_room'
        ? 'Incognito tabs closed: too many profiles were in use at once.'
        : 'Chromium crashed, and its incognito tabs are gone.',
  }
}

export interface BrowserProfilesState {
  /** Null until read, and with a worker that has no profiles. */
  list: BrowserProfileList | null
  refresh: () => Promise<void>
}

export function useBrowserProfiles(iii: ExtensionIii): BrowserProfilesState {
  const [list, setList] = useState<BrowserProfileList | null>(null)
  const refresh = useCallback(
    () =>
      listBrowserProfiles(iii)
        .then(setList)
        // What was read before stays.
        .catch(() => undefined),
    [iii],
  )
  useEffect(() => {
    void refresh()
  }, [refresh])
  return { list, refresh }
}
