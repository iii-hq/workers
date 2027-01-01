/** What a card of another worker shows: what is known of the four kinds, and where one leads. */

import type { Thing, ThingKind, Tone } from './api'
import type { Hue } from './hue'

export interface Look {
  hue: Hue
  worker: string
}

/** By the kind, as the design has them. */
export const LOOKS: Readonly<Record<ThingKind['kind'], Look>> = {
  ticket: { hue: 'indigo', worker: 'Kanban' },
  pull: { hue: 'blue', worker: 'GitHub' },
  file: { hue: 'lime', worker: 'Storage' },
  rows: { hue: 'fuchsia', worker: 'Database' },
}

/** Null for a kind that this page does not know: it has a title all the same. */
export const lookOf = (kind: string): Look | null =>
  Object.hasOwn(LOOKS, kind) ? LOOKS[kind as ThingKind['kind']] : null

/** A page of this console, on whichever machine its address was written. */
const PAGE = /^https?:\/\/(?:localhost|127\.0\.0\.1|\[::1\])(?::\d+)?\/(#\/worker\/.+)$/

/**
 * Where a card leads, or null when nothing opens it. Somebody else sent it: only what a browser may open. The address of
 * a page on the sender's machine leads to the same page on the reader's own.
 */
export function leadsTo(url: string, here: string): string | null {
  const page = PAGE.exec(url)
  if (page) return `${here.replace(/#.*$/, '')}${page[1]}`
  try {
    return ['http:', 'https:', 'iii:'].includes(new URL(url).protocol) ? url : null
  } catch {
    return null
  }
}

/** So many of the lanes of a ticket are drawn, with the one it is in: the first and the last of them. */
export function lanesNear(at: number, all: number, most: number): [number, number] {
  const from = Math.max(0, Math.min(at - Math.floor(most / 2), all - most))
  return [from, Math.min(all, from + most) - 1]
}

/** Who has a ticket, of "Assigned to bia". */
export const assigned = (text: string): string | null => /^Assigned to (.+)$/.exec(text)?.[1] ?? null

const passed = (tone: Tone) => tone === 'success'

/** The checks in words: what did not pass is what counts. */
export function checked(marks: Thing['marks']): string {
  if (marks.length === 0) return ''
  const failed = marks.filter((m) => m.tone === 'danger').length
  const runs = marks.filter((m) => m.tone === 'warning').length
  const words = [failed && `${failed} failed`, runs && `${runs} still running`].filter(Boolean).join(', ')
  if (words) return words
  const good = marks.filter((m) => passed(m.tone)).length
  return good === marks.length
    ? marks.length === 1
      ? 'The check passed'
      : `All ${good} checks passed`
    : `${good} of ${marks.length} checks passed`
}

/** How much of the room its bar takes, in percent. What is below nothing has none. */
export function partOf(value: number, rows: Thing['rows']): number {
  const most = Math.max(0, ...rows.map((row) => row.value))
  return most > 0 && value > 0 ? Math.max(1, Math.round((value / most) * 100)) : 0
}

/** Said to somebody who does not see the card. */
export const named = (thing: Thing): string =>
  [lookOf(thing.kind)?.worker, thing.key, thing.title, thing.state].filter(Boolean).join(', ')
