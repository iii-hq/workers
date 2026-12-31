import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { shellRowSummary } from '../words'

const ok = (details: unknown) => ({ content: [], details })
const ended = (exit_code: number | null, more = {}) =>
  ok({ exit_code, stdout: '', stderr: '', timed_out: false, ...more })

function words(
  functionId: string,
  input: unknown,
  extra: Partial<FunctionCallMessage> = {},
) {
  return shellRowSummary({
    id: 'm',
    role: 'function-call',
    functionId,
    input,
    output: ok({}),
    createdAt: 0,
    ...extra,
  })
}

const inside = 'pears'
const refused = {
  error: { details: { status: 'denied', denied_by: 'user' } },
}

describe('shell::exec', () => {
  const make = { command: 'make', args: ['site'] }

  it('says what the agent said it is for', () => {
    const extra = { description: ' Build the site ' }
    for (const output of [ended(0), ended(3), refused, undefined]) {
      expect(words('shell::exec', make, { ...extra, output })?.title).toBe(
        'Build the site',
      )
    }
    expect(
      words('shell::exec_bg', make, {
        ...extra,
        running: true,
        output: undefined,
      })?.title,
    ).toBe('Build the site')
  })

  it('says plainly that it ran one where nobody said more', () => {
    for (const description of [undefined, '', '  \n']) {
      expect(
        words('shell::exec', make, { description, output: ended(0) }),
      ).toEqual({ title: 'Ran a command' })
    }
    expect(
      words('shell::exec', make, { running: true, output: undefined }),
    ).toEqual({ title: 'Running a command' })
    expect(words('shell::exec', make, { output: refused })).toEqual({
      title: 'Declined to run a command',
      subtitle: 'declined',
    })
    expect(words('shell::exec_bg', make, { output: ended(0) })?.title).toBe(
      'Started a command in the background',
    )
  })

  it('says plainly what waits for approval', () => {
    const held = { pendingApproval: true, output: undefined }
    const description = 'Build the site'
    expect(words('shell::exec', make, { ...held, description })?.title).toBe(
      'Run a command',
    )
  })

  it.each([
    [ended(3), 'exit 3'],
    [ended(null), 'killed'],
    [ended(null, { timed_out: true }), 'timed out'],
  ])('a command that did not succeed failed: %#', (output, subtitle) => {
    expect(words('shell::exec', make, { output })).toEqual({
      title: 'Ran a command',
      subtitle,
      failed: true,
    })
  })

  it('gives the code of an error', () => {
    const error = { code: 'S210', message: `not allowed: sort ${inside}` }
    expect(words('shell::exec', make, { output: { error } })).toEqual({
      title: 'Failed to run a command',
      subtitle: 'failed · S210',
    })
    const said = { error: `could not start sort ${inside}` }
    expect(words('shell::exec', make, { output: said })?.subtitle).toBe(
      'failed',
    )
  })
})

describe('what runs, what it printed and what was searched for', () => {
  const printed = { stdout: inside, stderr: `Error: ${inside}` }
  const outputs: [string, Partial<FunctionCallMessage>][] = [
    ['waits', { pendingApproval: true, output: undefined }],
    ['runs', { running: true, output: undefined }],
    ['got no answer', { output: undefined }],
    ['ended', { output: ended(0, printed) }],
    ['failed', { output: ended(1, printed) }],
    ['was killed', { output: ended(null, printed) }],
    ['never started', { output: { error: { message: inside } } }],
    ['failed in words', { output: { error: inside } }],
    [
      'was refused',
      { output: { error: { ...refused.error, message: inside } } },
    ],
    [
      'was stopped',
      { output: { error: { message: inside, details: { error: 'interrupted' } } } },
    ],
  ]
  const calls: [string, unknown][] = [
    ['shell::exec', { command: `sort ${inside}` }],
    ['shell::exec', { command: inside, args: ['--key', inside] }],
    ['shell::exec_bg', { command: `sort ${inside}` }],
    ['shell::fs::grep', { pattern: inside, path: 'src' }],
    ['shell::fs::sed', { pattern: inside, path: 'src' }],
    ['shell::fs::sed', { pattern: inside, files: ['a.ts'] }],
  ]

  it.each(outputs)('are left to the opened card by a call that %s', (_, extra) => {
    for (const [functionId, input] of calls) {
      const summary = words(functionId, input, extra)
      expect(summary?.title).toBeTruthy()
      expect(JSON.stringify(summary)).not.toContain(inside)
    }
  })

  it.each(['failed', 'killed', 'finished', 'running'])(
    'are left to the opened card by a look at a job that is %s',
    (status) => {
      for (const exit_code of [null, 0, 2]) {
        const job = { status, exit_code, argv: ['sort', inside], ...printed }
        expect(
          JSON.stringify(
            words('shell::status', { job_id: 'j' }, { output: ok({ job }) }),
          ),
        ).not.toContain(inside)
      }
    },
  )
})

describe('shell::fs', () => {
  it('names the file and opens it', () => {
    expect(words('shell::fs::read', { path: '/repo/src/a.ts' })).toEqual({
      title: 'Read a.ts',
      link: { text: 'a.ts', to: { file: '/repo/src/a.ts' } },
    })
  })

  it.each([
    ['a deleted file', 'shell::fs::rm', { path: '/r/a.ts' }, 'Deleted a.ts'],
    [
      "a sandbox's file",
      'shell::fs::read',
      { path: '/r/a.ts', target: { kind: 'sandbox', sandbox_id: 's' } },
      'Read a.ts',
    ],
    [
      'several files',
      'shell::fs::write',
      { files: [{ path: '/a' }, { path: '/b' }] },
      'Wrote 2 files',
    ],
  ])('%s has nothing to open', (_, id, input, title) => {
    expect(words(id, input)).toEqual({ title })
  })

  it('a moved file is where it went, one that did not move where it was', () => {
    const input = { src: '/r/old.ts', dst: '/r/new.ts' }
    expect(words('shell::fs::mv', input)?.title).toBe('Moved new.ts')
    expect(
      words('shell::fs::mv', input, { output: { error: 'no' } }),
    ).toEqual({ title: 'Failed to move old.ts', subtitle: 'no' })
  })

  it('a replacement that failed inside a call that succeeded failed', () => {
    const results = [
      { path: '/r/a.bin', replacements: 0, success: false, error: 'binary' },
    ]
    expect(
      words(
        'shell::fs::sed',
        { files: ['/r/a.bin'], pattern: 'a', replacement: 'b' },
        { output: ok({ results, total_replacements: 0 }) },
      ),
    ).toEqual({ title: 'Failed to edit a.bin', subtitle: 'failed', failed: true })
  })

  it('does not claim to have edited what it left as it was', () => {
    const output = ok({ results: [], total_replacements: 0 })
    expect(
      words('shell::fs::sed', { files: ['/r/a.ts'], pattern: 'a' }, { output }),
    ).toEqual({ title: 'Found nothing to change in a.ts' })
  })

  it('a replacement in a folder that failed everywhere failed', () => {
    const results = [
      { path: 'a', replacements: 0, success: false, error: 'binary' },
      { path: 'b', replacements: 0, success: false, error: 'binary' },
    ]
    expect(
      words(
        'shell::fs::sed',
        { path: 'src', pattern: 'a', replacement: 'b' },
        { output: ok({ results, total_replacements: 0 }) },
      ),
    ).toEqual({
      title: 'Failed to edit files in src',
      subtitle: '2 of 2 failed',
      failed: true,
    })
  })

  it('does not claim to have made a folder that was there', () => {
    const output = ok({ created: false, already_existed: true, path: '/r/a' })
    expect(
      words('shell::fs::mkdir', { path: '/r/a', parents: true }, { output }),
    ).toEqual({ title: 'Found the folder /r/a already there' })
  })

  it('says where a search looked', () => {
    const input = { pattern: 'TODO', path: 'src' }
    expect(words('shell::fs::grep', input)?.title).toBe('Searched files in src')
    const description = 'Find what is left to do'
    expect(words('shell::fs::grep', input, { description })?.title).toBe(
      description,
    )
  })
})

describe('background commands', () => {
  it('a look at a job that failed shows the failure', () => {
    const job = { status: 'failed', exit_code: 2, stderr: 'no such pear' }
    expect(
      words('shell::status', { job_id: 'j' }, { output: ok({ job }) }),
    ).toMatchObject({
      subtitle: 'It failed: exit 2',
      failed: true,
    })
  })

  it.each([
    [
      'the engine call failed',
      { status: 'failed', stderr: 'engine error: no such sandbox' },
      { subtitle: 'It failed', failed: true },
    ],
    [
      'a signal ended it',
      { status: 'failed', stderr: '' },
      { subtitle: 'It failed', failed: true },
    ],
    [
      'it ran into the time limit',
      {
        status: 'killed',
        stderr:
          'step 1\nbackground job exceeded the host hard cap of 500ms and was killed',
      },
      { subtitle: 'It ran out of time', failed: true },
    ],
    [
      'a sandbox ran out of time',
      { status: 'killed', stderr: 'engine error: Handler { code: "S200" }' },
      { subtitle: 'It ran out of time', failed: true },
    ],
    [
      'somebody ended it',
      { status: 'killed', stderr: 'listening on 3000' },
      { subtitle: 'It was ended before it was done' },
    ],
  ])('says how a job without an exit code ended: %s', (_, more, end) => {
    const job = { exit_code: null, stdout: '', ...more }
    expect(
      words('shell::status', { job_id: 'j' }, { output: ok({ job }) }),
    ).toEqual({ title: 'Checked a background command', ...end })
  })

  it('does not claim to have ended what was not running', () => {
    expect(
      words(
        'shell::kill',
        { job_id: 'j' },
        { output: ok({ killed: false, reason: 'already finished' }) },
      ),
    ).toEqual({
      title: 'Found no background command to end',
      subtitle: 'It was not running',
    })
  })
})
