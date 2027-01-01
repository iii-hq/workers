import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage } from '@/types/chat'
import { copyableResult, opensAsSheet } from './CallDetailsSheet'
import { groupDuration, groupSubjects } from './CallGroupHead'
import { callRuns } from './call-runs'
import { callWords } from './call-words'

let n = 0
const call = (
  functionId: string,
  input: unknown,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id: `c${n++}`,
  role: 'function-call',
  functionId,
  input,
  output: {},
  createdAt: 1_000,
  ...extra,
})
const read = (path: string, extra?: Partial<FunctionCallMessage>) =>
  call('coder::read-file', { path }, extra)
const FAILED = { error: { message: 'no' } }
const failed = (message: FunctionCallMessage) => message.output === FAILED
const runs = (calls: FunctionCallMessage[]) =>
  callRuns(calls, (entry) => entry, failed).map(({ kind, entries }) => [
    kind,
    entries.length,
  ])

describe('callRuns', () => {
  it('puts files read one after the other in one row', () => {
    expect(
      runs([read('a.ts'), read('b.ts'), call('shell::exec', {}), read('c.ts')]),
    ).toEqual([
      ['reads', 2],
      [undefined, 1],
      [undefined, 1],
    ])
  })

  it('leaves a read the agent explained, one that runs and one that failed alone', () => {
    expect(
      runs([
        read('a.ts'),
        read('b.ts', { description: 'Look for the policy' }),
        read('c.ts', { running: true, output: undefined }),
        read('d.ts', { output: FAILED }),
      ]).every(([kind]) => kind === undefined),
    ).toBe(true)
  })

  it('puts the attempts at one thing together, up to the one that worked', () => {
    const attempt = (output: unknown) =>
      call('shell::exec', { command: 'npm test' }, { output })
    expect(
      runs([attempt(FAILED), attempt(FAILED), attempt({}), attempt({})]),
    ).toEqual([
      ['attempts', 3],
      [undefined, 1],
    ])
    // Other arguments are another thing.
    expect(
      runs([attempt(FAILED), call('shell::exec', { command: 'npm run lint' })]),
    ).toEqual([
      [undefined, 1],
      [undefined, 1],
    ])
  })

  it('puts sub-agents sent together in one row, and observes in another', () => {
    const spawn = () => call('harness::spawn', { task: 'Look' })
    const observe = () => call('harness::observe', { function_id: 'a::b' })
    expect(runs([spawn(), spawn(), observe(), observe(), observe()])).toEqual([
      ['agents', 2],
      ['observes', 3],
    ])
  })
})

describe('the head of a batch', () => {
  it('names what it worked on, each once and without credentials', () => {
    expect(
      groupSubjects(
        [
          read('src/a.ts'),
          read('src/a.ts'),
          call('shell::exec', { command: 'TOKEN=hunter2 make' }),
          call('billing::charge', {}),
        ],
        [],
      ),
    ).toEqual(['a.ts', 'TOKEN=••• make', 'billing::charge'])
  })

  it('takes from the first call to the end of the last, when that is known', () => {
    expect(
      groupDuration([
        read('a.ts', { durationMs: 20 }),
        read('b.ts', { createdAt: 4_000, durationMs: 500 }),
      ]),
    ).toBe(3_500)
    expect(groupDuration([read('a.ts')])).toBeNull()
  })
})

describe('an opened call on a phone', () => {
  const sheet = (message: FunctionCallMessage) =>
    opensAsSheet(
      message,
      callWords(message.functionId, message.input, message.output),
    )

  it('takes the screen for a diff, a long output and a running command', () => {
    expect(sheet(call('coder::update-file', { files: [] }))).toBe(true)
    const long = { stdout: 'line\n'.repeat(40), exit_code: 0 }
    expect(
      sheet(call('shell::exec', { command: 'ls' }, { output: long })),
    ).toBe(true)
    expect(
      sheet(
        call(
          'shell::exec',
          { command: 'ls' },
          { running: true, output: undefined },
        ),
      ),
    ).toBe(true)
  })

  it('opens under its row for a short answer and for an approval', () => {
    expect(
      sheet(call('billing::charge', { amount: 1 }, { output: { id: 1 } })),
    ).toBe(false)
    expect(
      sheet(
        call(
          'shell::exec',
          { command: 'x'.repeat(2_000) },
          { pendingApproval: true, output: undefined },
        ),
      ),
    ).toBe(false)
  })

  it('copies what someone would paste', () => {
    expect(copyableResult({ stdout: 'a', stderr: 'b' })).toEqual({
      label: 'Copy output',
      text: 'a\nb',
    })
    expect(
      copyableResult({
        content_matches: [{ path: 'a.ts', line: 3, text: 'x' }],
      }),
    ).toEqual({ label: 'Copy results', text: 'a.ts:3: x' })
    expect(copyableResult({ error: { message: 'no' } })).toBeNull()
    expect(copyableResult({ ok: true })).toBeNull()
  })
})
