import {
  type ActionForms,
  actionTitle,
  callState,
  failedEntries,
  namedFiles,
} from '@iii-dev/console-ui/row-words'
import { describe, expect, it } from 'vitest'
import { unreadOutput } from '@/components/function-call/row-summary'

const READ: ActionForms = ['read', 'reading', 'read']
const failure = (details: unknown) => ({
  error: { kind: 'function_error', message: 'no', details, content: [] },
})

describe('callState', () => {
  it.each([
    ['waiting', { pendingApproval: true, running: true }],
    ['running', { running: true }],
    ['done', { output: { content: [], details: null } }],
    // A Stop while an earlier call ran: this one never started.
    ['unanswered', { output: undefined }],
    ['done', { output: [{ error: 'a row that holds one' }] }],
    ['failed', { output: failure(null) }],
    ['failed', { output: { error: 'boom' } }],
    ['failed', { output: failure({ status: 'denied' }) }],
    ['failed', { output: failure({ error: 'cancelled' }) }],
    [
      'declined',
      { output: failure({ status: 'denied', denied_by: 'user', reason: '' }) },
    ],
    ['declined', { output: failure({ error: 'hook_denied' }) }],
    ['declined', { output: failure({ error: 'policy_denied' }) }],
    [
      'stopped',
      { output: failure({ error: 'cancelled', cancelled_by: 'user' }) },
    ],
    ['stopped', { output: failure({ error: 'interrupted' }) }],
    ['unread', { output: unreadOutput(true) }],
    ['done', { output: unreadOutput(false) }],
  ])('%s', (state, message) => {
    expect(callState(message)).toBe(state)
  })
})

describe('actionTitle', () => {
  it.each([
    ['waiting', 'Read a.ts'],
    ['running', 'Reading a.ts'],
    ['done', 'Read a.ts'],
    ['failed', 'Failed to read a.ts'],
    ['declined', 'Declined to read a.ts'],
    ['stopped', 'Stopped reading a.ts'],
    ['unread', 'Read a.ts'],
    ['unanswered', 'Read a.ts'],
  ] as const)('%s: %s', (state, sentence) => {
    expect(actionTitle(state, READ, 'a.ts')).toBe(sentence)
  })

  it('stands without a thing', () => {
    expect(actionTitle('running', READ)).toBe('Reading')
  })
})

describe('failedEntries', () => {
  const ok = { success: true }
  const no = { success: false, error: 'no such file' }

  it.each([
    ['nothing failed', [ok, ok], undefined],
    ['nothing in it', [], undefined],
    ['no batch', { success: false }, undefined],
    ['some failed', [ok, no, no], { all: false, line: '2 of 3 failed' }],
    ['all failed', [no, no], { all: true, line: '2 of 2 failed' }],
    ['the only one, and why', [no], { all: true, line: 'no such file' }],
    [
      'the only one, with an error object',
      [{ success: false, error: { message: 'too large' } }],
      { all: true, line: 'too large' },
    ],
    [
      'the only one, without a reason',
      [{ success: false, error: ' ' }],
      { all: true },
    ],
    [
      'what is no entry',
      [null, 'x', no],
      { all: false, line: '1 of 3 failed' },
    ],
  ])('%s', (_, results, said) => {
    expect(failedEntries(results)).toEqual(said)
  })
})

describe('namedFiles', () => {
  const one = (file: string, text: string) => ({
    thing: text,
    link: { text, to: { file } },
  })

  it.each([
    ['none', [], undefined],
    ['none that is a path', ['', ' ', undefined, 7], undefined],
    ['one', ['/repo/src/a.ts'], one('/repo/src/a.ts', 'a.ts')],
    ['one of Windows', ['C:\\repo\\a.ts'], one('C:\\repo\\a.ts', 'a.ts')],
    ['a folder', ['/repo/src/'], one('/repo/src/', 'src')],
    ['the root', ['/'], one('/', '/')],
    ['one beside an empty one', ['', 'a.ts'], one('a.ts', 'a.ts')],
    ['several', ['a.ts', 'b.ts', 'c.ts'], { thing: '3 files' }],
  ])('%s', (_, paths, named) => {
    expect(namedFiles(paths)).toEqual(named)
  })
})
