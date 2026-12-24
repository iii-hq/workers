import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { withoutSecrets } from '@iii-dev/console-ui/row-words'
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
    ['done', { output: ok({ exit_code: 0 }) }, { title: "Ran make 'my site' in a sandbox" }],
    ['running', { running: true, output: undefined }, { title: "Running make 'my site' in a sandbox" }],
    [
      'declined',
      { output: { error: { details: { status: 'denied', denied_by: 'user' } } } },
      { title: "Declined to run make 'my site' in a sandbox" },
    ],
    [
      'exited nonzero',
      { output: ok({ exit_code: 2, stderr: 'no such pear\nmore' }) },
      { title: "Ran make 'my site' in a sandbox", subtitle: 'exit 2 · no such pear', failed: true },
    ],
    [
      'killed',
      { output: ok({ exit_code: null, stderr: 'x' }) },
      { title: "Ran make 'my site' in a sandbox", subtitle: 'killed', failed: true },
    ],
    [
      'out of time',
      { output: { error: { message: JSON.stringify(wire('S200', 'exec timed out after 10 ms')) } } },
      { title: "Failed to run make 'my site' in a sandbox", subtitle: 'timed out', failed: true },
    ],
    [
      'an error that came back as the answer',
      { output: ok(wire('S002', 'sandbox not found: s')) },
      { title: "Failed to run make 'my site' in a sandbox", subtitle: 'sandbox not found: s', failed: true },
    ],
  ])('%s', (_, extra, summary) => {
    expect(words('exec', make, extra)).toEqual(summary)
  })

  it('reads the other ways to give a command, and covers a secret in it', () => {
    expect(words('exec', { argv: ['ls', '-la'] })?.title).toBe('Ran ls -la in a sandbox')
    expect(words('exec', { cmd: 'API_KEY=abc deploy' })?.title).toBe('Ran API_KEY=••• deploy in a sandbox')
    expect(withoutSecrets('git clone https://me:pw@x.dev/a')).toBe('git clone https://•••@x.dev/a')
  })

  it('names the kind of script', () => {
    expect(words('run', { code: 'ls', lang: 'bash' })?.title).toBe('Ran a shell script in a sandbox')
    expect(words('run', { code: 'x', lang: 'constructor' })?.title).toBe('Ran code in a sandbox')
  })

  it.each(['exec', 'run', 'create', 'fs::ls', 'fs::read', 'fs::grep', 'fs::sed'])('%s has none without input', (op) => {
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
      title: 'Creating a sandbox with node',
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
    ['fs::grep', { path: '/app', pattern: 'TODO' }, {}, { title: 'Searched a sandbox for “TODO” in /app' }],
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
      { title: 'Failed to edit a.ts in a sandbox', subtitle: 'binary', failed: true },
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
