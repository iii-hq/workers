/**
 * The strings and named values the app shows: counts, column and priority
 * names, the named hues. Times are the host's (`Timestamp`), which has the
 * person's timezone and language. Pure: no `iii`.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Column } from './api'

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** A lane count: `999`, then `1.2k`, `12k`. */
export function count(n: number): string {
  if (n < 1000) return String(n)
  const k = n / 1000
  return `${k < 10 ? k.toFixed(1).replace(/\.0$/, '') : Math.floor(k)}k`
}

/** `1 ticket`, `3 tickets`. */
export const plural = (n: number, one: string) => `${n} ${n === 1 ? one : `${one}s`}`

/** For how long: `1 min` at least, `3 h`, `2 days`. */
export function lasting(ms: number): string {
  const min = Math.max(1, Math.floor(ms / 60_000))
  if (min < 60) return `${min} min`
  return min < 24 * 60 ? `${Math.floor(min / 60)} h` : plural(Math.floor(min / (24 * 60)), 'day')
}

/** `2026-10-30` → `Oct 30`; anything else is no date. Read as text, so no timezone moves the day. */
export function shortDate(day: string | null | undefined): string | null {
  const match = day?.match(/^(\d{4})-(\d{2})-(\d{2})/)
  const month = match ? MONTHS[Number(match[2]) - 1] : undefined
  return match && month ? `${month} ${Number(match[3])}` : null
}

/**
 * An action of a menu that chooses one of several: the one it is now has the host's mark, and only that one. A phone
 * writes the mark where the hint is ("On", and "Off" for a false one), so the two never go together.
 */
export const mark = (now: boolean, hint?: string): { checked?: true; hint?: string } =>
  now ? { checked: true } : hint ? { hint } : {}

export function statusLabel(columns: readonly Column[], status: string): string {
  return columns.find((c) => c.id === status)?.label ?? status
}

/** `high` → `High`. */
export function priorityLabel(priority: string): string {
  return priority ? priority.charAt(0).toUpperCase() + priority.slice(1) : 'No priority'
}

/** 0 = the most urgent configured priority (the last), 1 the next; -1 for the others and unknown ones. */
export function priorityRank(priority: string, priorities: readonly string[]): number {
  const i = priorities.indexOf(priority)
  if (i < 0) return -1
  const fromTop = priorities.length - 1 - i
  return fromTop <= 1 && i > 0 ? fromTop : -1
}

/** The named colors of the catalogue (`hue`): the project and agent colors. */
export const HUES = ['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const

/** A project's or agent's color as a hue; anything else is `none`. */
export function hueOf(color: string | null | undefined): Hue {
  return color && (HUES as readonly string[]).includes(color) ? (color as Hue) : 'none'
}

/** A project's colour: amber says "waits for you" and green "in time", so a project in one of them is grey. */
export function projectHue(color: string | null | undefined): Hue {
  const hue = hueOf(color)
  return hue === 'amber' || hue === 'green' ? 'none' : hue
}

/** `text`, at most `max` characters, cut at a word where there is one near the end. */
export function cut(text: string, max: number): string {
  const chars = [...text]
  if (chars.length <= max) return text
  const start = chars.slice(0, max - 1).join('')
  const word = start.lastIndexOf(' ')
  return `${(word > max * 0.6 ? start.slice(0, word) : start).trimEnd()}…`
}

/** Words that stay on one line. */
export const whole = (text: string) => text.replace(/ /g, '\u00a0')

export const sameIds = (a: readonly string[], b: readonly string[]) =>
  a.length === b.length && a.every((id, i) => id === b[i])

export const last = <T>(list: readonly T[]): T | undefined => list[list.length - 1]

/** `a`, `a and b`, `a, b and c`. */
export const listed = (words: readonly string[]) =>
  words.length < 2 ? (words[0] ?? '') : `${words.slice(0, -1).join(', ')} and ${last(words)}`

/**
 * Pill icons another worker names: the ones the app draws pass, any other
 * becomes `tag` (an unknown name draws a neutral square).
 */
const PILL_ICONS = new Set([
  'calendar',
  'clock',
  'timer',
  'flag',
  'bell',
  'bell-ring',
  'tag',
  'star',
  'zap',
  'flame',
  'bug',
  'link',
  'globe',
  'mail',
  'user',
  'users',
  'bot',
  'rocket',
  'target',
  'triangle-alert',
  'info',
  'check',
  'circle-check',
  'git-branch',
  'git-pull-request',
  'git-merge',
  'message-circle',
  'lock',
  'shield',
  'heart',
])

export const pillIcon = (name: string): string => (PILL_ICONS.has(name.trim()) ? name.trim() : 'tag')

/** A ticket's one-line share text. */
export const shareText = (key: string, title: string) => (title ? `${key}: ${title}` : key)

/** A milestone where one is chosen: its place, then its name. */
export const numbered = (m: { n: number; name: string }): string => `${m.n}. ${cut(m.name, 60)}`

/**
 * The weight of a name with a number after it: a long one takes the line and gives way, so that the number stays whole;
 * a short one takes none, and has the number right beside it.
 */
export const yields = (name: string, letters = 16): 1 | undefined => (name.length > letters ? 1 : undefined)
