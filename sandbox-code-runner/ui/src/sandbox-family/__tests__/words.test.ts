import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { sandboxRowSummary } from '../words'

const ok = (details: unknown) => ({ content: [], details })
const wire = (code: string, message: string) => ({ type: 'x', code, message })
const waiting = { pendingApproval: true, output: undefined }

const words = (op: string, input: unknown, extra: Partial<FunctionCallMessage> = {}) =>
  sandboxRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `sandbox::${op}`,
    input,
    output: ok({}),
    createdAt: 0,
    ...extra,
  })

describe('commands and scripts', () => {
  const make = { sandbox_id: 's', cmd: 'make', args: ['my site'] }

  it.each([
    ['done', { output: ok({ exit_code: 0 }) }, { title: 'Ran a command in a sandbox' }],
    ['running', { running: true, output: undefined }, { title: 'Running a command in a sandbox' }],
    [
      'declined',
      { output: { error: { details: { status: 'denied', denied_by: 'user' } } } },
      { title: 'Declined to run a command in a sandbox' },
    ],
    [
      'exited nonzero',
      { output: ok({ exit_code: 2, stderr: 'no such pear\nmore' }) },
      { title: 'Ran a command in a sandbox', subtitle: 'exit 2', failed: true },
    ],
    [
      'killed',
      { output: ok({ exit_code: null, stderr: 'x' }) },
      { title: 'Ran a command in a sandbox', subtitle: 'killed', failed: true },
    ],
    [
      'out of time',
      { output: { error: { message: JSON.stringify(wire('S200', 'exec timed out after 10 ms')) } } },
      { title: 'Failed to run a command in a sandbox', subtitle: 'timed out', failed: true },
    ],
    [
      'an error that came back as the answer',
      { output: ok(wire('S002', 'sandbox not found: s')) },
      { title: 'Failed to run a command in a sandbox', subtitle: 'failed · S002', failed: true },
    ],
  ])('%s', (_, extra, summary) => {
    expect(words('exec', make, extra)).toEqual(summary)
  })

  it('says what the agent said it is for, and plainly what waits for approval', () => {
    const description = 'Build the site'
    expect(words('exec', make, { description })?.title).toBe(description)
    expect(words('exec', make, { ...waiting, description })?.title).toBe('Run a command in a sandbox')
  })

  it.each([
    ['exec', { cmd: 'sort', args: ['pears'] }],
    ['exec', { argv: ['sort', 'pears'] }],
    ['run', { code: 'sort("pears")', lang: 'node' }],
    ['fs::grep', { pattern: 'pears', path: '/app' }],
    ['fs::sed', { pattern: 'pears', path: '/app' }],
    ['create', { image: 'https://me:pears@x.dev/node' }],
  ])('%s leaves what was asked for and what came back to the opened row', (op, input) => {
    const printed = { stdout: 'pears', stderr: 'Error: pears' }
    const states: Partial<FunctionCallMessage>[] = [
      waiting,
      { running: true, output: undefined },
      { output: undefined },
      { output: ok({ exit_code: 0, ...printed }) },
      { output: ok({ exit_code: 1, ...printed }) },
      { output: { error: 'pears' } },
      { output: ok(wire('S002', 'pears')) },
    ]
    for (const state of states) expect(JSON.stringify(words(op, input, state))).not.toContain('pears')
  })

  it('names the kind of script', () => {
    expect(words('run', { code: 'ls', lang: 'bash' })?.title).toBe('Ran a shell script in a sandbox')
    expect(words('run', { code: 'x', lang: 'constructor' })?.title).toBe('Ran code in a sandbox')
  })

  it.each(['create', 'fs::ls', 'fs::read', 'fs::sed'])('%s has none without input', (op) => {
    expect(words(op, undefined)).toBeNull()
    expect(words(op, { args: 'half' })).toBeNull()
  })
})

describe('the sandbox itself', () => {
  it('opens the one that was made, not one that is still being made', () => {
    const output = ok({ sandbox_id: 's1', image: 'node' })
    expect(words('create', { image: 'node', name: 'web' }, { output })).toEqual({
      title: 'Created the sandbox web',
      link: { text: 'web', to: { page: 'sandbox', context: { sandboxId: 's1' } } },
    })
    expect(words('create', { image: 'node' }, { running: true, output: undefined })).toEqual({
      title: 'Creating a sandbox',
    })
  })

  it('says that the files go before the person agrees', () => {
    expect(words('stop', { sandbox_id: 's' }, waiting)?.title).toBe('Stop a sandbox and delete its files')
    expect(words('stop', { sandbox_id: 's' }, { output: ok({ stopped: true }) })).toEqual({
      title: 'Stopped a sandbox',
    })
  })
})

describe('files have no link: they are not on this machine', () => {
  const path = '/app/a.ts'

  it.each([
    ['fs::read', { path }, {}, { title: 'Read a.ts in a sandbox' }],
    ['fs::write', { path }, {}, { title: 'Wrote a.ts in a sandbox' }],
    ['fs::ls', { path: '/app' }, {}, { title: 'Listed a sandbox’s files in /app' }],
    ['fs::grep', { path: '/app', pattern: 'TODO' }, {}, { title: 'Searched a sandbox’s files in /app' }],
    ['fs::mkdir', { path: '/app' }, { created: false }, { title: 'Found the folder /app already in a sandbox' }],
    ['fs::rm', { path }, { removed: true }, { title: 'Deleted a.ts in a sandbox' }],
    ['fs::rm', { path }, { removed: false }, { title: 'Found no a.ts to delete in a sandbox' }],
    ['fs::mv', { src: path, dst: '/app/b.ts' }, { moved: true }, { title: 'Moved b.ts in a sandbox' }],
    ['fs::mv', { src: path, dst: '/b.ts' }, { moved: false }, { title: 'Failed to move a.ts in a sandbox', failed: true }],
    ['fs::sed', { files: [path] }, { results: [], total_replacements: 0 }, { title: 'Found nothing to change in a.ts in a sandbox' }],
    [
      'fs::sed',
      { files: [path] },
      { results: [{ path, success: false, error: 'binary' }] },
      { title: 'Failed to edit a.ts in a sandbox', subtitle: 'failed', failed: true },
    ],
    [
      'fs::sed',
      { path: '/app' },
      { results: [{ success: true }, { success: false, error: 'binary' }], total_replacements: 1 },
      { title: 'Edited files in /app in a sandbox', subtitle: '1 of 2 failed', failed: true },
    ],
  ])('%s %j', (op, input, details, summary) => {
    expect(words(op, input, { output: ok(details) })).toEqual(summary)
  })

  it('names what goes with a folder before the person agrees', () => {
    expect(words('fs::rm', { path: '/app', recursive: true }, waiting)?.title).toBe(
      'Delete app and everything in it in a sandbox',
    )
  })
})
