import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import type { FormAction, FormAnswered, FormField, FormPart, OpenForm } from './types'

/** What a person typed or picked, by part and field; nothing is filled in for them. */
export type FormDraft = Record<string, Record<string, string | string[]>>
export type FormContent = Record<string, Record<string, unknown>>

const MOST_BUTTONS = 6

/** The one choice a form is, when it asks nothing else: its options are then the buttons that answer it. */
export function soleChoice(form: OpenForm): { part: FormPart; field: FormField } | null {
  const [part, ...others] = form.parts
  if (!part || others.length > 0 || part.fields.length !== 1) return null
  const [field] = part.fields
  return field.kind === 'choice' && field.options.length <= MOST_BUTTONS ? { part, field } : null
}

/** `record`'s own value: the server picks the names, and `constructor` or `__proto__` may be one. */
const own = <T>(record: Record<string, T> | undefined, name: string): T | undefined =>
  record !== undefined && Object.hasOwn(record, name) ? record[name] : undefined

function typedValue(field: FormField, raw: string | string[] | undefined): unknown {
  if (Array.isArray(raw)) return raw.length > 0 || field.required ? raw : undefined
  // Blank is no answer, save where the empty text is the only one the field takes.
  if (raw === undefined || raw === '') {
    const onlyBlank = field.kind === 'string' && field.required && field.max === 0
    return onlyBlank ? '' : undefined
  }
  if (field.kind === 'boolean') return raw === 'true'
  // Text that is no number goes as typed: the worker says what the field takes. A whole number is digits only,
  // since `Number` turns 1e-324 and 1.0000000000000001 into whole ones.
  if (field.kind === 'integer') return /^\s*[+-]?\d+\s*$/.test(raw) ? Number(raw) : raw
  if (field.kind === 'number') {
    const n = Number(raw)
    return Number.isFinite(n) && raw.trim() !== '' ? n : raw
  }
  return raw
}

/** The answer's `content`: a field left blank is left out. */
export function contentOf(form: OpenForm, draft: FormDraft): FormContent {
  return Object.fromEntries(
    form.parts.map((part) => {
      const typed = own(draft, part.key)
      const values = part.fields.map((field) => [field.name, typedValue(field, own(typed, field.name))] as const)
      return [part.key, Object.fromEntries(values.filter(([, value]) => value !== undefined))]
    }),
  )
}

/** The labels of the required fields still blank. */
export function missingFields(form: OpenForm, draft: FormDraft): string[] {
  const content = contentOf(form, draft)
  return form.parts.flatMap((part) =>
    part.fields.filter((f) => f.required && own(content[part.key], f.name) === undefined).map((f) => f.label),
  )
}

/** What a field takes, when the server said. */
export function fieldHint(field: FormField): string {
  const { min, max } = field
  const unit = field.kind === 'string' ? ' characters' : field.kind === 'choices' ? ' choices' : ''
  const bounds =
    min !== null && max !== null
      ? `${min} to ${max}${unit}`
      : min !== null
        ? `At least ${min}${unit}`
        : max !== null
          ? `At most ${max}${unit}`
          : ''
  return [field.format, bounds].filter(Boolean).join(' · ')
}

/** The labels of whole numbers this page would round before they are sent. */
export function unsafeFields(form: OpenForm, draft: FormDraft): string[] {
  const content = contentOf(form, draft)
  return form.parts.flatMap((part) =>
    part.fields
      .filter((f) => {
        const value = own(content[part.key], f.name)
        return f.kind === 'integer' && typeof value === 'number' && !Number.isSafeInteger(value)
      })
      .map((f) => f.label),
  )
}

/** One answer given on this page and what became of it. */
export interface Answered {
  id: string
  server: string
  tool: string
  action: FormAction
  answered: FormAnswered
  ms: number
}

/** What a rejected call to the worker says about the answer: only that nobody knows, unless it never left. */
export function lostAnswer(err: unknown): FormAnswered {
  const absent = errorCode(err)?.toLowerCase() === 'function_not_found'
  const message = absent
    ? 'The mcp-client worker is not running, so the answer was not sent.'
    : `The worker did not say what became of the answer (${errorMessage(err)}). It may have gone out: check before calling the tool again. Reload this page to see whether the form is still open.`
  return { outcome: absent ? 'not_sent' : 'unknown', message, result: null }
}

const didNothing = (a: Answered): boolean => a.answered.outcome === 'not_sent'

/** The answers with `next` in: one form's latest says it all, but a second answer that did nothing takes nothing
 * from the first. */
export const withAnswer = (all: Answered[], next: Answered): Answered[] =>
  didNothing(next) && all.some((a) => a.id === next.id && !didNothing(a))
    ? all
    : [next, ...all.filter((a) => a.id !== next.id)]

/** The forms that can still be answered. One whose answer may have gone out is not offered again, whatever a list
 * read before says. */
export function stillOpen(forms: OpenForm[], answers: Answered[]): OpenForm[] {
  const over = answers.filter((a) => !didNothing(a))
  return forms.filter((form) => !over.some((a) => a.id === form.id && a.server === form.server))
}

/** One server's forms still to answer, why the last try of one did nothing, and the answers to show. */
export function splitForms(forms: OpenForm[], answers: Answered[], server: string) {
  const mine = answers.filter((a) => a.server === server)
  const refused = new Map(mine.filter(didNothing).map((a) => [a.id, a]))
  const open = formsOf(stillOpen(forms, answers), server)
  const shown = new Set(open.map((form) => form.id))
  return {
    open,
    refused,
    ended: mine.filter((a) => a.answered.outcome !== 'asked_again' && !shown.has(a.id)),
  }
}

export const formsOf = (forms: OpenForm[], server: string): OpenForm[] => forms.filter((f) => f.server === server)

export const waitingText = (n: number): string => `${n} ${n === 1 ? 'form' : 'forms'} waiting`
