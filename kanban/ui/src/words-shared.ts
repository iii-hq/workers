/** What the words of the tickets (`words.ts`) and of the plan (`plan-words.ts`) share. */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'

export type Fields = Record<string, unknown>
export type Words = FunctionCallRowSummary | null

export const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
export const count = (value: unknown): number | undefined => (Array.isArray(value) ? value.length : undefined)
export const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? '' : 's'}`

/** One line, short enough that the words behind it ("to Done") stay on the row. */
export const text = (value: unknown): string | undefined => {
  if (typeof value !== 'string') return undefined
  const letters = Array.from(value.replace(/\s+/g, ' ').trim())
  if (letters.length === 0) return undefined
  return letters.length > 90 ? `${letters.slice(0, 89).join('').trimEnd()}…` : letters.join('')
}

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
/** What a call names a thing by, when a person can read it: a key or a name, not an internal id. */
export const readable = (ref: unknown) => {
  const name = text(ref)
  return name && !UUID.test(name) ? name : undefined
}

/** `in_review` as `In review`: the answer has the column's id, not its label. */
export const columnName = (status: string) => {
  const words = status.replace(/_/g, ' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}

export const LIST: ActionForms = ['list', 'listing', 'listed']
export const UPDATE: ActionForms = ['update', 'updating', 'updated']

/** `Listed 12 tickets`, `Listed 25 of 40 tickets`, `Found no tickets`; no number without an answer. */
export function listed(
  message: FunctionCallMessage,
  noun: string,
  shown: number | undefined,
  { total, where = '', filtered = false }: { total?: unknown; where?: string; filtered?: boolean } = {},
): FunctionCallRowSummary {
  const state = callState(message)
  if (state !== 'done' || shown === undefined) return { title: actionTitle(state, LIST, `${noun}s${where}`) }
  const all = typeof total === 'number' ? total : shown
  if (all === 0) return { title: `Found no ${filtered ? 'matching ' : ''}${noun}s${where}` }
  const what = all > shown ? `${shown} of ${plural(all, noun)}` : plural(shown, noun)
  return { title: actionTitle(state, LIST, `${what}${where}`) }
}
