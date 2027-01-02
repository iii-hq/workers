import { describe, expect, it } from 'vitest'
import {
  type Answered,
  contentOf,
  fieldHint,
  formsOf,
  lostAnswer,
  missingFields,
  soleChoice,
  splitForms,
  stillOpen,
  unsafeFields,
  waitingText,
  withAnswer,
} from '../src/forms'
import { statusBarText } from '../src/presentation'
import type { FormAnswered, FormField, OpenForm } from '../src/types'
import { list, NOW, server } from './fixtures/servers'

const field = (over: Partial<FormField> = {}): FormField => ({
  name: 'approval_choice',
  label: 'Allow this?',
  description: null,
  required: true,
  kind: 'choice',
  options: [
    { value: 'ALLOW_ONCE', label: 'Allow once' },
    { value: 'DENY_ONCE', label: "Don't allow" },
  ],
  format: null,
  min: null,
  max: null,
  ...over,
})
const form = (fields: FormField[], over: Partial<OpenForm> = {}): OpenForm => ({
  id: 'f1',
  server: 'linear',
  tool: 'send',
  asked_at: NOW,
  expires_at: NOW + 1000,
  parts: [{ key: 'p', message: 'm', fields }],
  ...over,
})
const other = (kind: FormField['kind'], over: Partial<FormField> = {}) =>
  field({ name: kind, label: kind, kind, options: [], required: false, ...over })

describe('forms', () => {
  it('answers by button only a form that is one choice', () => {
    expect(soleChoice(form([field()]))?.field.name).toBe('approval_choice')
    expect(soleChoice(form([field(), other('string')]))).toBeNull()
    expect(soleChoice(form([other('boolean')]))).toBeNull()
    expect(soleChoice(form([]))).toBeNull()
    const part = { key: 'q', message: '', fields: [field()] }
    expect(soleChoice(form([], { parts: [part, { ...part, key: 'r' }] }))).toBeNull()
    const many = Array.from({ length: 7 }, (_, i) => ({ value: `${i}`, label: `${i}` }))
    expect(soleChoice(form([field({ options: many })]))).toBeNull()
  })

  it('sends typed values, leaves blanks out and fills nothing in', () => {
    const f = form([other('string'), other('number'), other('integer'), other('boolean'), other('choices')])
    expect(contentOf(f, {})).toEqual({ p: {} })
    const typed = { p: { string: 'a', number: '1.5', integer: '2', boolean: 'false', choices: ['x'] } }
    expect(contentOf(f, typed)).toEqual({ p: { string: 'a', number: 1.5, integer: 2, boolean: false, choices: ['x'] } })
    expect(contentOf(f, { p: { string: '', number: 'abc', choices: [] } })).toEqual({ p: { number: 'abc' } })
  })

  it('sends a whole number as it was typed, never one that rounding made whole', () => {
    const f = form([other('integer')])
    const sent = (integer: string) => contentOf(f, { p: { integer } }).p.integer
    expect([sent('2'), sent(' -7 '), sent('+5')]).toEqual([2, -7, 5])
    for (const typed of ['1e-324', '1.0000000000000001', '1.5', '1e3', 'x']) expect(sent(typed)).toBe(typed)
  })

  it('sends the empty text only where nothing else fits', () => {
    const blank = (max: number | null, required = true) => {
      const f = form([other('string', { required, max })])
      return [contentOf(f, {}).p, missingFields(f, {})]
    }
    expect(blank(0)).toEqual([{ string: '' }, []])
    expect(blank(3)).toEqual([{}, ['string']])
    expect(blank(0, false)).toEqual([{}, []])
  })

  it('takes the names a server picks as they are', () => {
    const named = (name: string) => other('string', { name, label: name, required: true })
    const fields = [named('constructor'), named('__proto__')]
    const f = form([], { parts: [{ key: '__proto__', message: '', fields }] })
    expect(missingFields(f, {})).toEqual(['constructor', '__proto__'])
    const typed = JSON.parse('{"__proto__": {"constructor": "a", "__proto__": "b"}}')
    expect(missingFields(f, typed)).toEqual([])
    expect(JSON.stringify(contentOf(f, typed))).toBe('{"__proto__":{"constructor":"a","__proto__":"b"}}')
  })

  it('names the required fields still blank', () => {
    const f = form([field(), other('string')])
    expect(missingFields(f, {})).toEqual(['Allow this?'])
    expect(missingFields(f, { p: { approval_choice: 'ALLOW_ONCE' } })).toEqual([])
  })

  it('names whole numbers it would round', () => {
    const f = form([other('integer'), other('number')])
    const typed = (integer: string) => unsafeFields(f, { p: { integer, number: '9007199254740993' } })
    expect(typed('9007199254740991')).toEqual([])
    expect(typed('9007199254740993')).toEqual(['integer'])
    expect(typed(`-${'9'.repeat(400)}`)).toEqual(['integer'])
    expect(typed('1.5')).toEqual([])
  })

  it('says not sent only when the answer cannot have left', () => {
    const gone = lostAnswer({ code: 'function_not_found', message: 'function not found' })
    expect(gone.outcome).toBe('not_sent')
    for (const err of [new Error('timeout'), { code: 'TIMEOUT', message: 'x' }, 'connection lost', undefined]) {
      const lost = lostAnswer(err)
      expect(lost.outcome).toBe('unknown')
      expect(lost.message).toContain('It may have gone out')
      expect(lost.message).toContain('whether the form is still open')
    }
  })

  it('offers a form again only while its answer did nothing, and keeps outcomes per server', () => {
    const said = (outcome: FormAnswered['outcome'], over: Partial<Answered> = {}): Answered => ({
      id: 'f1',
      server: 'linear',
      tool: 'send',
      action: 'accept',
      answered: { outcome, message: 'why', result: null },
      ms: 1,
      ...over,
    })
    const open = [form([field()])]
    const ids = (answers: Answered[], forms = open) => {
      const split = splitForms(forms, answers, 'linear')
      return [split.open.map((f) => f.id), [...split.refused.keys()], split.ended.map((a) => a.id)]
    }
    expect(ids([])).toEqual([['f1'], [], []])
    expect(ids([said('not_sent')])).toEqual([['f1'], ['f1'], []])
    expect(ids([said('not_sent')], [])).toEqual([[], ['f1'], ['f1']])
    // The list still names the form for a moment, or for good when the page lost the reply.
    for (const over of ['done', 'failed', 'unknown'] as const) expect(ids([said(over)])).toEqual([[], [], ['f1']])
    expect(ids([said('asked_again')], [form([], { id: 'f2' })])).toEqual([['f2'], [], []])
    expect(ids([said('done', { server: 'docs' })])).toEqual([['f1'], [], []])
    const twice = withAnswer([said('not_sent'), said('done', { id: 'f0' })], said('done'))
    expect(twice.map((a) => [a.id, a.answered.outcome])).toEqual([
      ['f1', 'done'],
      ['f0', 'done'],
    ])
    // A second click on a form that ended meanwhile is refused: the first answer still counts.
    for (const first of ['done', 'failed', 'unknown'] as const)
      expect(withAnswer([said(first)], said('not_sent'))).toEqual([said(first)])
    expect(withAnswer([said('not_sent')], said('not_sent'))).toHaveLength(1)
    // What is counted as waiting is what can be answered.
    expect(stillOpen(open, [said('unknown')])).toEqual([])
    expect(stillOpen(open, [said('not_sent')])).toEqual(open)
  })

  it('says what a field takes and how many forms wait', () => {
    expect(fieldHint(other('string', { min: 2, max: 3 }))).toBe('2 to 3 characters')
    expect(fieldHint(other('string', { format: 'email' }))).toBe('email')
    expect(fieldHint(other('integer', { min: 0 }))).toBe('At least 0')
    expect(fieldHint(other('choices', { max: 2 }))).toBe('At most 2 choices')
    expect(waitingText(1)).toBe('1 form waiting')
    expect(formsOf([form([]), form([], { server: 'docs' })], 'docs')).toHaveLength(1)
    expect(statusBarText(list([server()]), 2)).toMatch(/ · 2 forms waiting$/)
    expect(statusBarText(list([server()]))).not.toContain('waiting')
  })
})
