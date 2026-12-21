/**
 * A new schedule begun and left: what was typed in the form, kept on the device until it is saved or dropped. A host
 * closes a page without asking, so what was typed is not lost with it.
 */

import type { JsonObject } from '@iii-dev/native-ui'
import type { AsWhat, Missed, Overlap } from './api'
import type { Form } from './sentence'

/** The key in `iii.storage`: one draft per engine and worker. */
export const DRAFT = 'draft'

export interface Draft {
  /** The form's own id: a save whose answer was lost, made again from the draft, makes no second schedule. */
  id: string
  line: string
  form: Form
  timezone: string
  /** Whether it runs an agent, when that was chosen. */
  runsAgent: boolean | null
  as: AsWhat | null
  prompt: string
  fn: string
  input: string
  name: string
  missed: Missed
  overlap: Overlap
}

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)
const TIME = /^\d{2}:\d{2}$/
const DATE = /^\d{4}-\d{2}-\d{2}$/

function formOf(v: unknown): Form | null {
  const o = v && typeof v === 'object' ? (v as Record<string, unknown>) : null
  if (!o) return null
  if (o.kind === 'every' && typeof o.every === 'number' && o.every > 0) return { kind: 'every', every: o.every }
  if (o.kind === 'days' && Array.isArray(o.days) && Array.isArray(o.times)) {
    const days = o.days.filter((d): d is number => Number.isInteger(d) && d >= 0 && d < 7)
    const times = o.times.filter((t): t is string => typeof t === 'string' && TIME.test(t))
    return days.length && times.length ? { kind: 'days', days, times } : null
  }
  if (o.kind === 'once' && DATE.test(str(o.date) ?? '') && TIME.test(str(o.time) ?? ''))
    return { kind: 'once', date: o.date as string, time: o.time as string }
  if (o.kind === 'expression' && typeof o.expression === 'string')
    return { kind: 'expression', expression: o.expression }
  return null
}

function asOf(v: unknown): AsWhat | null {
  const o = v && typeof v === 'object' ? (v as Record<string, unknown>) : null
  if (typeof o?.profile === 'string') return { profile: o.profile }
  if (typeof o?.model === 'string') return { model: o.model }
  return null
}

/** A draft as it was kept, or null when there is none or it can't be read. */
export function readDraft(raw: unknown): Draft | null {
  const o = raw && typeof raw === 'object' && !Array.isArray(raw) ? (raw as Record<string, unknown>) : null
  const id = str(o?.id)
  const form = formOf(o?.form)
  const timezone = str(o?.timezone)
  if (!o || !id || !/^[0-9a-f]{32}$/.test(id) || !form || !timezone) return null
  return {
    id,
    line: str(o.line) ?? '',
    form,
    timezone,
    // `wakes` is the key drafts saved before the rename used.
    runsAgent: typeof o.runsAgent === 'boolean' ? o.runsAgent : typeof o.wakes === 'boolean' ? o.wakes : null,
    as: asOf(o.as),
    prompt: str(o.prompt) ?? '',
    fn: str(o.fn) ?? '',
    input: str(o.input) ?? '',
    name: str(o.name) ?? '',
    missed: o.missed === 'run_once' ? 'run_once' : 'skip',
    overlap: o.overlap === 'queue' ? 'queue' : 'skip',
  }
}

/** A draft as it is kept. */
export const keptDraft = (d: Draft): JsonObject => JSON.parse(JSON.stringify(d)) as JsonObject

/** What a draft is, in a few words: its name, what it does, or the sentence it began with. */
export function draftText(d: Draft): string {
  const what =
    d.name.trim() || (d.runsAgent === false ? d.fn.trim() : d.prompt.trim()) || d.fn.trim() || d.prompt.trim()
  return what || d.line.trim() || 'Nothing named yet'
}
