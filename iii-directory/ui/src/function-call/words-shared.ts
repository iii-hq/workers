/** What the words of the directory's calls (`words.ts`) and of its kits (`kit-words.ts`) share. */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, type CallState, callState } from '@iii-dev/console-ui/row-words'

export type Fields = Record<string, unknown>
export type Words = FunctionCallRowSummary | null

export const CREATE: ActionForms = ['create', 'creating', 'created']
export const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
export const EDIT: ActionForms = ['edit', 'editing', 'edited']
export const LIST: ActionForms = ['list', 'listing', 'listed']
export const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
export const READ: ActionForms = ['read', 'reading', 'read']
export const SEARCH: ActionForms = ['search', 'searching', 'searched']

export const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
export const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? '' : 's'}`

/** One line, short enough that the words behind it stay on the row. */
export function text(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined
  const line = value.replace(/\s+/g, ' ').trim()
  return line.length > 90 ? `${line.slice(0, 89).trimEnd()}…` : line || undefined
}

/** Opens one thing on the directory's own page. `text` may cut a long id short, so a link takes it whole. */
export function openIn(context: Record<string, unknown>) {
  const whole = Object.entries(context).map(([key, value]) => [key, String(value).trim()])
  return { page: 'directory', context: Object.fromEntries(whole) as Record<string, string> }
}

export function say(state: CallState, forms: ActionForms, thing: string, link?: FunctionCallRowSummary['link']) {
  const title = actionTitle(state, forms, thing)
  // Only what is surely there: not what a call has yet to make or failed to find.
  return link && state === 'done' ? { title, link } : { title }
}

/** `Listed 12 skills`, `Found 3 skills for “git”`, `Found no skills`; no number without an answer. */
export function listed(state: CallState, noun: string, rows: unknown, search?: string): FunctionCallRowSummary {
  const about = search ? ` for “${search}”` : ''
  if (state !== 'done' || !Array.isArray(rows)) {
    return say(state, search ? SEARCH : LIST, `${noun}s${about}`)
  }
  if (rows.length === 0) return { title: `Found no ${noun}s${about}` }
  return { title: `${search ? 'Found' : 'Listed'} ${plural(rows.length, noun)}${about}` }
}

/**
 * Why a call failed, without what the worker adds for the agent: its error
 * code, the ids it might have meant and the function to call next.
 */
export function withReason(message: FunctionCallMessage, words: Words): Words {
  if (!words || words.subtitle || callState(message) !== 'failed') return words
  const { error } = fields(message.output)
  const said = typeof error === 'string' ? error : fields(error).message
  if (typeof said !== 'string') return words
  const reason = said
    // `directory::skills::get: remote error (invocation_failed): handler error: …`, or the function alone.
    .replace(/^(?:[\w-]+(?:::[\w-]+)+: )?(?:(?:remote error \(\w+\): |invocation_failed:\s*)?handler error:\s*)?/i, '')
    .replace(/^D\d+ (?:not_found|invalid_input):\s*/, '')
    .replace(/ (?:Did you mean|Next): [\s\S]*$/, '')
    // git repeats the address, sign-in and all.
    .replace(/(:\/\/)[^\s/@'"]+@/g, '$1')
    .replace(/(:\/\/[^\s?#'"]+)[?#][^\s'"]*/g, '$1')
    .trim()
  return reason ? { ...words, subtitle: reason.charAt(0).toUpperCase() + reason.slice(1) } : words
}
