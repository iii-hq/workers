import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import type { FunctionCallMessage } from '@/types/chat'

export const ASK = 'secrets::form::ask'
export const GET = 'secrets::form::get'
export const FILL = 'secrets::form::fill'
export const DEFER = 'secrets::form::not-now'
export const CHANGED = 'secrets::form::on-changed'

export const duration = {
  once: 'One use',
  conversation: 'Until this chat is deleted',
  'until-removed': 'Until I remove it',
}
export type Keep = keyof typeof duration
export type Values = Record<string, string>
export type Refusal = { field?: string; message: string }

export interface Field {
  id: string
  label: string
  kind: 'secret' | 'text' | 'email' | 'phone' | 'address'
  hint?: string
  where?: string
  suggested?: string
  destination?: boolean
  fixed_by?: string
}

export interface View {
  form_id: string
  session_id: string
  title: string
  why: string
  for: string
  name: string
  ref: string
  fields: Field[]
  keep: Keep
  keep_options: Keep[]
  checks: boolean
  commands: boolean
  newcomer?: { connected_at: string; known: boolean }
  replaces?: { filled_at: string; elsewhere: boolean }
  state: 'waiting' | 'filled' | 'refused' | 'not_now' | 'withdrawn' | 'lapsed'
  kept: boolean
  checked: boolean
  gone_by?: 'used' | 'removed' | 'conversation' | 'replaced'
  last_used_at?: string
  told?: string
}

export const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const text = (value: unknown): value is string =>
  typeof value === 'string' && value.trim() !== ''
const optional = (value: unknown) =>
  value === undefined || typeof value === 'string'

/** The call identifies a form. Only get supplies the words and fields to draw. */
export function identify(message: FunctionCallMessage) {
  if (message.functionId !== ASK || message.running || message.pendingApproval)
    return null
  if (record(message.output) && 'error' in message.output) return null
  const details = unwrapEnvelope(message.output)
  if (
    !record(details) ||
    details.status !== 'awaiting_answer' ||
    !record(details.form)
  )
    return null
  const { form_id: id, v } = details.form
  if (
    v !== 1 ||
    !text(id) ||
    details.question_id !== id ||
    !text(details.session_id)
  )
    return null
  if (message.sessionId && message.sessionId !== details.session_id) return null
  return { id, session: details.session_id }
}

function validField(field: unknown): field is Field {
  if (
    !record(field) ||
    !text(field.id) ||
    !/^[a-z][a-z0-9_-]{0,31}$/.test(field.id)
  )
    return false
  if (
    !text(field.kind) ||
    !['secret', 'text', 'email', 'phone', 'address'].includes(field.kind)
  )
    return false
  if (field.destination !== undefined && typeof field.destination !== 'boolean')
    return false
  if (
    field.kind === 'secret' &&
    (field.suggested !== undefined || field.destination || field.fixed_by)
  )
    return false
  if (
    field.fixed_by !== undefined &&
    (!text(field.fixed_by) || !text(field.suggested))
  )
    return false
  return (
    text(field.label) &&
    optional(field.suggested) &&
    optional(field.where) &&
    optional(field.hint)
  )
}

export function validView(value: unknown): value is View {
  if (
    !record(value) ||
    !text(value.state) ||
    !text(value.form_id) ||
    !text(value.session_id)
  )
    return false
  if (
    ![
      'waiting',
      'filled',
      'refused',
      'not_now',
      'withdrawn',
      'lapsed',
    ].includes(value.state)
  )
    return false
  const { fields, keep_options: options, newcomer, replaces } = value
  return (
    text(value.title) &&
    text(value.for) &&
    text(value.why) &&
    text(value.name) &&
    value.ref === `secret://${value.name}` &&
    optional(value.told) &&
    optional(value.last_used_at) &&
    [value.checks, value.commands, value.kept, value.checked].every(
      (flag) => typeof flag === 'boolean',
    ) &&
    (newcomer === undefined ||
      (record(newcomer) &&
        text(newcomer.connected_at) &&
        typeof newcomer.known === 'boolean')) &&
    (replaces === undefined ||
      (record(replaces) &&
        text(replaces.filled_at) &&
        typeof replaces.elsewhere === 'boolean')) &&
    Array.isArray(fields) &&
    fields.length > 0 &&
    fields.length <= 6 &&
    fields.every(validField) &&
    new Set(fields.map((field) => field.id)).size === fields.length &&
    Array.isArray(options) &&
    options.includes(value.keep) &&
    options.every((key) => text(key) && Object.hasOwn(duration, key))
  )
}

export function refusal(raw: unknown, view: View, values: Values): Refusal {
  const fallback = { message: 'Check the fields and try again.' }
  if (!record(raw) || !text(raw.message) || raw.message.length > 240)
    return fallback
  const message = raw.message
  if (
    Object.values(values).some(
      (value) => value.trim() && message.includes(value.trim()),
    )
  )
    return fallback
  const field = view.fields.find((field) => field.id === raw.field)?.id
  return {
    message: raw.by_reader === true ? `${view.for} says “${message}”` : message,
    field,
  }
}

/** Compare the terms shown to the person, independent of object key order. */
export function terms(view: View) {
  return JSON.stringify([
    view.form_id,
    view.session_id,
    view.for,
    view.name,
    view.title,
    view.why,
    view.fields.map((f) => [
      f.id,
      f.label,
      f.kind,
      f.suggested,
      f.destination,
      f.fixed_by,
      f.hint,
      f.where,
    ]),
    view.checks,
    view.replaces?.filled_at,
    view.replaces?.elsewhere,
    view.keep_options,
    view.keep,
    view.commands,
    view.newcomer?.connected_at,
    view.newcomer?.known,
    view.state,
  ])
}
