/**
 * How much of each account's plan is used, from `harness::accounts::list`. The answer
 * is cut down here: of an account only its id, the name a person gave it and its
 * windows go any further. The words are those of `/usage-limits` in the chat.
 */

import { formatDateTime } from '@iii-dev/console-ui/format'
import { shown } from './usage'

const HOUR = 3_600_000
const LENGTH_MS = { five_hour: 5 * HOUR, week: 168 * HOUR } as const
const LENGTH_NAME = { five_hour: '5 hours', week: 'This week' } as const
/** Older figures say how old they are. */
const OLD_MS = 2 * 60_000

export interface Window {
  /** "5 hours", "This week · Opus". */
  label: string
  lengthMs: number
  usedPercent: number
  resetsAtMs: number | null
  /** Its reset has come since somebody read it: how much is used now, nobody knows. */
  over: boolean
}

export interface Reading {
  asOfMs: number
  windows: Window[]
  /** The latest reading failed; these are the last good figures. */
  failed: boolean
}

export interface Account {
  id: string
  name: string
  signedOut: boolean
  /** Null: nobody has read its figures yet. */
  reading: Reading | null
  /** Somebody asked for a reading just now, and none came. */
  missed: boolean
}

/** The accounts of one kind: Claude Code's, Codex's. */
export interface Family {
  id: string
  accounts: Account[]
}

type Raw = Record<string, unknown>
const record = (value: unknown): Raw => (value && typeof value === 'object' ? (value as Raw) : {})
const list = (value: unknown): Raw[] => (Array.isArray(value) ? value.map(record) : [])
const word = (value: unknown): string | null => (typeof value === 'string' && value.trim() !== '' ? value : null)
const number = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) ? value : null)

function windowOf(raw: Raw): Window | null {
  const { kind } = raw
  const usedPercent = number(raw.used_percent)
  if ((kind !== 'five_hour' && kind !== 'week') || usedPercent === null) return null
  const names = [word(record(raw.group).name), LENGTH_NAME[kind], word(raw.model)]
  return {
    label: names.flatMap((name) => (name ? [shown(name)] : [])).join(' · '),
    lengthMs: LENGTH_MS[kind],
    usedPercent: Math.round(Math.min(100, Math.max(0, usedPercent))),
    resetsAtMs: number(raw.resets_at_ms),
    over: raw.reset_since_read === true,
  }
}

function readingOf(raw: unknown): Reading | null {
  const usage = record(raw)
  const asOfMs = number(usage.as_of_ms)
  if (asOfMs === null) return null
  return {
    asOfMs,
    windows: list(usage.windows).flatMap((window) => windowOf(window) ?? []),
    // Without the provider's words: they may name whose account it is.
    failed: Object.keys(record(usage.error)).length > 0,
  }
}

/** The name a person gave, or none: an address is no name to show. */
function givenName(account: Raw): string | null {
  const name = word(account.name)
  const email = word(account.email)
  return name && !name.includes('@') && name !== email ? shown(name) : null
}

export function familiesOf(answer: unknown): Family[] {
  return list(record(answer).harnesses).flatMap((family) => {
    const id = word(family.id)
    if (!id) return []
    const kind = shown(word(family.name) ?? id)
    const accounts = list(family.accounts).flatMap((account, at): Account[] => {
      const accountId = word(account.id)
      if (!accountId) return []
      return [
        {
          id: accountId,
          name: `${kind} · ${givenName(account) ?? at + 1}`,
          signedOut: account.state === 'signed_out',
          reading: readingOf(account.usage),
          missed: false,
        },
      ]
    })
    return accounts.length > 0 ? [{ id, accounts }] : []
  })
}

/** `known` with the figures of a `harness::accounts::usage::read`. Whom it leaves out keeps the old ones, marked. */
export function withReadings(known: readonly Family[], answer: unknown): Family[] {
  const read = list(record(answer).harnesses)
  return known.map((family) => {
    const rows = list(read.find(({ id }) => id === family.id)?.accounts)
    return {
      ...family,
      accounts: family.accounts.map((account) => {
        const row = rows.find(({ id }) => id === account.id)
        const reading = row ? readingOf(row.usage) : null
        return { ...account, reading: reading ?? account.reading, missed: !reading }
      }),
    }
  })
}

/** A newer list, `next`. Whom a reading left out stays marked until there are other figures. */
export function keepMissed(known: readonly Family[], next: readonly Family[]): Family[] {
  return next.map((family) => {
    const before = known.find(({ id }) => id === family.id)?.accounts ?? []
    return {
      ...family,
      accounts: family.accounts.map((account) => {
        const same = before.find(({ id }) => id === account.id)
        return { ...account, missed: same?.missed === true && same.reading?.asOfMs === account.reading?.asOfMs }
      }),
    }
  })
}

/** Null: its reset has passed, and nobody has read it since. */
export function usedNow(window: Window, now: number): number | null {
  const passed = window.over || (window.resetsAtMs !== null && window.resetsAtMs <= now)
  return passed ? null : window.usedPercent
}

export type Level = 'normal' | 'high' | 'full'

export function levelOf(used: number): Level {
  return used >= 100 ? 'full' : used >= 80 ? 'high' : 'normal'
}

/** How much of a window's time is over, in percent: where even use would be. */
export function evenUse(window: Window, now: number): number | null {
  if (usedNow(window, now) === null || window.resetsAtMs === null) return null
  return Math.round(Math.min(1, Math.max(0, 1 - (window.resetsAtMs - now) / window.lengthMs)) * 100)
}

/** "Resets 16:40", "Resets tomorrow 09:00", "Resets Thu 09:00", "Resets Nov 22". */
export function resets(window: Window, now: number): string | null {
  const at = window.resetsAtMs
  if (usedNow(window, now) === null) return 'Reset since the last reading'
  if (at === null) return null
  const midnight = (ms: number) => new Date(ms).setHours(0, 0, 0, 0)
  const days = Math.round((midnight(at) - midnight(now)) / (24 * HOUR))
  const time = formatDateTime(at, { date: false, time: { hour: 'numeric', minute: '2-digit' } })
  if (days <= 0) return `Resets ${time}`
  if (days === 1) return `Resets tomorrow ${time}`
  if (days < 7) return `Resets ${new Date(at).toLocaleDateString('en-US', { weekday: 'short' })} ${time}`
  return `Resets ${formatDateTime(at, { time: false, date: { month: 'short', day: 'numeric' } })}`
}

/** What has to stand beside an account's figures: how old they are, or why there are none. */
export function noteOf({ signedOut, reading, missed }: Account, now: number): string | null {
  const failed = missed || reading?.failed
  if (!reading || reading.windows.length === 0) {
    if (signedOut) return 'Not signed in.'
    if (failed) return 'Couldn’t be read just now.'
    return reading ? 'Unknown: its provider names none.' : 'Unknown: nobody has read its limits yet.'
  }
  const old = now - reading.asOfMs >= OLD_MS ? ageOf(now - reading.asOfMs) : null
  if (failed) return `Couldn’t be read just now${old ? `; these are from ${old}` : ''}.`
  return old && `Read ${old}.`
}

function ageOf(ms: number): string {
  const minutes = Math.floor(ms / 60_000)
  if (minutes < 60) return `${minutes} minutes ago`
  if (minutes < 120) return 'an hour ago'
  return minutes < 48 * 60 ? `${Math.floor(minutes / 60)} hours ago` : `${Math.floor(minutes / 1440)} days ago`
}
