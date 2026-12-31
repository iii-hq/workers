import { describe, expect, it } from 'vitest'
import {
  errorSubtitle,
  formatRowDuration,
  normalizeRowSummary,
  resultSummary,
} from './row-summary'

describe('resultSummary', () => {
  it('counts a bare list and a single array field', () => {
    expect(resultSummary([1, 2, 3, 4])).toBe('4 results')
    expect(resultSummary({ files: [{}, {}, {}] })).toBe('3 files')
    expect(resultSummary({ matches: [{}] })).toBe('1 match')
    expect(resultSummary({ entries: [{}, {}] })).toBe('2 entries')
  })

  it('spells irregular plurals', () => {
    expect(resultSummary({ children: [] })).toBe('0 children')
    expect(resultSummary({ children: [{}] })).toBe('1 child')
    expect(resultSummary({ children: [{}, {}] })).toBe('2 children')
    expect(resultSummary({ people: [{}, {}] })).toBe('2 people')
  })

  it('keeps a noun that ends in ss whole', () => {
    expect(resultSummary({ in_progress: ['A'] })).toBe('1 in progress')
    expect(resultSummary({ classes: [{}] })).toBe('1 class')
  })

  it('says the state of a status report instead of counting its side list', () => {
    // harness::status on a child session: its own `children` is empty,
    // which read as "0 childrens" beside a sub-agent that exists.
    expect(
      resultSummary({
        session_id: 's_child',
        turn_id: 't1',
        status: 'completed',
        step: 3,
        turn_count: 1,
        children: [],
        observing: false,
        result: 'pong',
      }),
    ).toBe('completed')
    expect(resultSummary({ status: 'awaiting_approval' })).toBe(
      'awaiting approval',
    )
  })

  it('counts a question card by its questions, not the status it was asked with', () => {
    // harness::ask returns `awaiting_answer`; after Send or Dismiss the row
    // must not keep saying so beside a settled card.
    expect(
      resultSummary({
        status: 'awaiting_answer',
        question_id: 'q1',
        session_id: 's1',
        turn_id: 't1',
        questions: [{ header: 'Pet' }],
      }),
    ).toBe('1 question')
  })

  it('unwraps the iii result envelope', () => {
    expect(
      resultSummary({
        content: [{ type: 'text', text: '...' }],
        details: { issues: [{}, {}] },
      }),
    ).toBe('2 issues')
  })

  it('reports a process exit code', () => {
    expect(resultSummary({ exit_code: 0, stdout: 'ok' })).toBe('exit 0')
  })

  it('stays quiet for shapes it cannot count', () => {
    expect(resultSummary(undefined)).toBeNull()
    expect(resultSummary('done')).toBeNull()
    expect(resultSummary({ a: [1], b: [2] })).toBeNull()
    expect(resultSummary({ error: { kind: 'boom' } })).toBeNull()
  })
})

describe('errorSubtitle', () => {
  it('prefers the message, then kind, then code', () => {
    expect(errorSubtitle({ error: { message: 'timed out after 5s' } })).toBe(
      'timed out after 5s',
    )
    expect(errorSubtitle({ error: { kind: 'not_found' } })).toBe('not_found')
    expect(errorSubtitle({ error: {} })).toBe('Failed')
    expect(errorSubtitle({ error: 'plain' })).toBe('plain')
  })

  it('names a gate denial', () => {
    expect(
      errorSubtitle({
        error: {
          kind: 'denied',
          details: { status: 'denied', denied_by: 'user', reason: 'no' },
        },
      }),
    ).toBe('Denied by user · no')
  })

  it('says who refused a call', () => {
    const said = (error: string) =>
      errorSubtitle({
        error: {
          message: 'on command equals "sort pears"',
          details: { error },
        },
      })
    expect(said('denied_by_person')).toBe('Denied by user')
    expect(said('hook_denied')).toBe('Denied by a hook')
    expect(said('policy_denied')).toBe('Denied by policy')
  })

  it.each([
    'claude-code::Bash',
    'claude-code::Grep',
    'agent::execute',
    'shell::exec',
    'shell::fs::grep',
    'sandbox::run',
    'code-runner::run',
    'coder::update-file',
  ])('only says how %s ended', (functionId) => {
    for (const error of ['pears', { message: 'bad pattern pears' }])
      expect(errorSubtitle({ error }, functionId)).toBe('Failed')
    const message = 'Exit code 127\nsort: pears not found'
    expect(errorSubtitle({ error: { message } }, functionId)).toBe('exit 127')
    const block = `\`\`\`\n${message}`
    expect(errorSubtitle({ error: { message: block } }, functionId)).toBe(
      'exit 127',
    )
  })

  it('returns null without an error envelope', () => {
    expect(errorSubtitle({ ok: true })).toBeNull()
    expect(errorSubtitle('text')).toBeNull()
  })
})

describe('formatRowDuration', () => {
  it('uses the shared console scale', () => {
    expect(formatRowDuration(87)).toBe('87ms')
    expect(formatRowDuration(1234)).toBe('1.2s')
    expect(formatRowDuration(0.4)).toBe('400μs')
  })
})

describe('normalizeRowSummary', () => {
  it('keeps a title and a subtitle as one clipped line each', () => {
    const summary = normalizeRowSummary({
      title: 'a\n b',
      subtitle: 'x'.repeat(200),
    })
    expect(summary?.title).toBe('a b')
    expect(summary?.subtitle).toHaveLength(160)
    expect(summary?.subtitle?.endsWith('…')).toBe(true)
  })

  it('refuses a summary with no title', () => {
    for (const value of [null, 'x', [], {}, { title: '  ' }, { title: 3 }]) {
      expect(normalizeRowSummary(value)).toBeNull()
    }
  })

  it('keeps failed only when it is true', () => {
    expect(normalizeRowSummary({ title: 't', failed: true })).toEqual({
      title: 't',
      failed: true,
    })
    for (const failed of [false, 'true', 1, {}]) {
      expect(normalizeRowSummary({ title: 't', failed })).toEqual({
        title: 't',
      })
    }
  })

  it('drops a subtitle that is not text', () => {
    expect(normalizeRowSummary({ title: 't', subtitle: 3 })).toEqual({
      title: 't',
    })
    expect(normalizeRowSummary({ title: 't', subtitle: ' ' })).toEqual({
      title: 't',
    })
  })
})
