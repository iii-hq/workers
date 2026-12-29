/**
 * Copying sign-ins from another browser (`browser::sign-ins::*`): this page
 * makes a code, the program `copy-sign-ins` on the other computer sends what the
 * person picked there, and they load it here. No name and no value of a cookie
 * ever gets to this page.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { z } from 'zod'

/**
 * Whether there is a release of `copy-sign-ins` to get. Until then nobody could
 * follow the first step, so neither the menu nor the palette offers it.
 */
export const PROGRAM_RELEASED = false

/**
 * Whether this page shows the iii at the address it is open at. The console
 * reads the pages of that one from `/ui` there, and those of an engine saved in
 * its switcher from elsewhere: the program would ask this address for a code
 * that another iii made.
 */
export function isAtItsOwnAddress(
  page: string = import.meta.url,
  address: string = window.location.origin,
): boolean {
  return page.startsWith(`${address}/ui/`)
}

/** The two ways to the dialog, both or neither: the menu's row and the
 * palette's command. */
export function waysToCopySignIns(
  hasProfiles: boolean,
  open: () => void,
  offered: boolean = PROGRAM_RELEASED && isAtItsOwnAddress(),
) {
  return {
    menu: offered && hasProfiles ? open : undefined,
    commands: offered
      ? [
          {
            id: 'copy-sign-ins',
            title: 'Copy sign-ins from another browser',
            detail: 'From a browser on your own computer into a profile',
            keywords: ['cookies', 'sign-ins', 'logins', 'copy', 'chrome', 'firefox', 'safari'],
            enabled: () => hasProfiles,
            run: open,
          },
        ]
      : [],
  }
}

const offerSchema = z.object({
  /** Names this copying in the other calls. */
  ticket: z.string(),
  secret_code: z.string(),
  /** How long the code works. */
  seconds: z.number(),
  /** The id of the profile they go into. */
  profile: z.string(),
})
export type SignInOffer = z.infer<typeof offerSchema>

const siteSchema = z.object({
  site: z.string(),
  cookies: z.number(),
  /** How many the profile has for it, which these replace. */
  replaces: z.number(),
  /** How many stayed on the other computer, by reason. */
  left_out: z.record(z.string(), z.number()),
  other_hosts: z.array(z.string()),
})
export type ArrivedSite = z.infer<typeof siteSchema>

const endedSchema = z.enum(['loaded', 'failed', 'cancelled', 'time_over', 'wrong_packages', 'gone'])
export type SignInsEnded = z.infer<typeof endedSchema>

const statusSchema = z.object({
  step: z.enum(['waiting', 'arrived', 'over']),
  ended: endedSchema.optional(),
  seconds: z.number(),
  words: z.string().optional(),
  sites: z.array(siteSchema),
  /** Absent while the profile is looked at, false when it couldn't be. */
  replaces_known: z.boolean().optional(),
})
export type SignInsStatus = z.infer<typeof statusSchema>

const loadSchema = z.object({
  profile: z.string(),
  sites: z.array(z.object({ site: z.string(), loaded: z.number(), refused: z.number() })),
  /** The one site that may have some of the old cookies and some of the new. */
  broke_off_at: z.string().optional(),
  browser_ended: z.boolean(),
  /** Sites that are as they were. */
  not_begun: z.array(z.string()),
})
export type LoadedSignIns = z.infer<typeof loadSchema>

/** A profile there is, or a new one by this name. The worker makes it, closed to
 * agents, once nothing else is wrong. */
export type SignInsInto = { profile: string } | { newProfile: string }

export async function offerSignIns(
  iii: ExtensionIii,
  into: SignInsInto,
  address: string,
): Promise<SignInOffer> {
  const profile =
    'newProfile' in into
      ? { profile: into.newProfile, new_profile: true }
      : { profile: into.profile }
  const offer = await iii.call<unknown>('browser::sign-ins::offer', { ...profile, address })
  return offerSchema.parse(offer)
}

export async function signInsStatus(iii: ExtensionIii, ticket: string): Promise<SignInsStatus> {
  return statusSchema.parse(await iii.call<unknown>('browser::sign-ins::status', { ticket }))
}

export async function loadSignIns(iii: ExtensionIii, ticket: string): Promise<LoadedSignIns> {
  return loadSchema.parse(await iii.call<unknown>('browser::sign-ins::load', { ticket }))
}

export async function cancelSignIns(iii: ExtensionIii, ticket: string): Promise<void> {
  await iii.call('browser::sign-ins::cancel', { ticket })
}

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? '' : 's'}`

/** The same words the program uses for them. */
const REASONS: Readonly<Record<string, string>> = {
  partitioned: "valid only inside another site, which can't be carried over",
  container: 'of a container or a private window',
  locked: "locked with a key that can't be had",
  expired: 'expired',
  unreadable: 'not readable',
  other_host: "for hosts the code doesn't name",
}

/** What stayed on the other computer, and for which hosts; null when nothing did. */
export function leftBehind(site: ArrivedSite): string | null {
  const parts = Object.entries(site.left_out)
    .filter(([, count]) => count > 0)
    .map(([reason, count]) => {
      const hosts =
        reason === 'other_host' && site.other_hosts.length > 0
          ? ` (${site.other_hosts.join(', ')})`
          : ''
      return `${count} ${REASONS[reason] ?? 'for another reason'}${hosts}`
    })
  return parts.length === 0 ? null : `Stayed there: ${parts.join('; ')}.`
}

/** What loading does to a site the profile already has something for. */
export function replaced(site: ArrivedSite): string | null {
  return site.replaces === 0
    ? null
    : `Replaces ${plural(site.replaces, 'cookie')} this profile has for it.`
}

/** `4:05` */
export function clock(seconds: number): string {
  const left = Math.max(0, Math.floor(seconds))
  return `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`
}

/** Why there is nothing to load any more. */
export function endedSentence(ended: SignInsEnded): string {
  switch (ended) {
    case 'loaded':
      return 'These sign-ins were loaded already.'
    case 'failed':
      return "Loading wasn't finished. The profile may have some of the cookies."
    case 'cancelled':
      return 'Cancelled. Nothing was loaded.'
    case 'time_over':
      return 'The time ran out. Nothing was loaded.'
    case 'wrong_packages':
      return "What arrived five times wasn't made for this code, so it was ended. Nothing was loaded."
    case 'gone':
      return 'This code was replaced by another one, or the browser worker started again. Nothing was loaded.'
  }
}

export function countOf(site: ArrivedSite): string {
  return plural(site.cookies, 'cookie')
}

interface Said {
  variant: 'success' | 'warn' | 'alert'
  headline: string
  detail: string
}

const listed = (what: string, sites: readonly string[]) =>
  sites.length === 0 ? [] : [`${what}: ${sites.join(', ')}.`]

/** What became of the sites. */
export function loadedSentences(done: LoadedSignIns): Said {
  const sites = done.sites.filter((site) => site.loaded > 0).map((site) => site.site)
  const refused = done.sites
    .filter((site) => site.refused > 0)
    .map((site) => `${plural(site.refused, 'cookie')} of ${site.site}`)
  if (done.broke_off_at !== undefined) {
    return {
      variant: 'alert',
      headline: `Loading broke off at ${done.broke_off_at}. Sign in there again in "${done.profile}".`,
      detail: [
        'That site may have some of the old cookies and some of the new ones.',
        ...(done.browser_ended
          ? listed('Chromium itself ended there, so check these too', sites)
          : listed('Loaded', sites)),
        ...listed('As before', done.not_begun),
        ...listed('Refused by the browser', refused),
      ].join(' '),
    }
  }
  return {
    variant: refused.length > 0 ? 'warn' : 'success',
    headline:
      sites.length === 0
        ? `Nothing was loaded into "${done.profile}".`
        : `Loaded ${plural(sites.length, 'site')} into "${done.profile}".`,
    detail:
      refused.length > 0
        ? listed('Refused by the browser', refused).join(' ')
        : 'Open a tab in that profile to use them.',
  }
}
