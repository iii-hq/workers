import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { withoutSecrets } from '@iii-dev/console-ui/row-words'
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

describe('shell::exec', () => {
  const make = { command: 'make', args: ['site'] }

  it('says what ran, in the tense of the call', () => {
    expect(words('shell::exec', make, { output: ended(0) })).toEqual({
      title: 'Ran make site',
    })
    expect(
      words('shell::exec', make, { running: true, output: undefined }),
    ).toEqual({ title: 'Running make site' })
    expect(
      words('shell::exec', make, {
        output: {
          error: { details: { status: 'denied', denied_by: 'user' } },
        },
      }),
    ).toEqual({ title: 'Declined to run make site' })
  })

  it.each([
    [ended(3), 'exit 3'],
    [
      ended(1, { stderr: '\nno such file\nmore', stdout: 'x' }),
      'exit 1 · no such file',
    ],
    [ended(2, { stdout: 'bad flag\n' }), 'exit 2 · bad flag'],
    [ended(null), 'killed'],
    [ended(null, { timed_out: true }), 'timed out'],
  ])('a command that did not succeed failed: %#', (output, subtitle) => {
    expect(words('shell::exec', make, { output })).toEqual({
      title: 'Ran make site',
      subtitle,
      failed: true,
    })
  })

  it('quotes an argument as the opened card does', () => {
    expect(
      words(
        'shell::exec',
        { command: 'sh', args: ['-c', 'echo hi'] },
        { output: ended(0) },
      )?.title,
    ).toBe("Ran sh -c 'echo hi'")
  })

  it('has no words before there is a command', () => {
    expect(words('shell::exec', undefined)).toBeNull()
    expect(words('shell::exec', { command: ' ' })).toBeNull()
  })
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
    ).toEqual({ title: 'Failed to edit a.bin', subtitle: 'binary', failed: true })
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

  it('names what was searched for, and where', () => {
    expect(
      words('shell::fs::grep', { pattern: 'TODO', path: 'src' })?.title,
    ).toBe('Searched for “TODO” in src')
  })
})

describe('background commands', () => {
  it('a look at a job that failed shows the failure', () => {
    const job = { status: 'failed', exit_code: 2, stderr: 'no such pear' }
    expect(
      words('shell::status', { job_id: 'j' }, { output: ok({ job }) }),
    ).toMatchObject({
      subtitle: 'It failed: exit 2 · no such pear',
      failed: true,
    })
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
      subtitle: 'already finished',
    })
  })
})

describe('withoutSecrets', () => {
  it('also covers what a failed command says', () => {
    const output = ended(1, { stderr: 'bad url https://me:pw@x.dev' })
    expect(words('shell::exec', { command: 'pull' }, { output })?.subtitle).toBe(
      'exit 1 · bad url https://•••@x.dev',
    )
  })

  it('is quick on a very long command', () => {
    const start = performance.now()
    withoutSecrets('-'.repeat(200_000))
    expect(performance.now() - start).toBeLessThan(200)
  })

  it.each([
    [
      "curl -H 'Authorization: Bearer abc.def' https://x.dev",
      "curl -H 'Authorization: •••' https://x.dev",
    ],
    ['git clone https://me:pw@x.dev/a.git', 'git clone https://•••@x.dev/a.git'],
    ['git clone https://ghp_abc@x.dev/a', 'git clone https://•••@x.dev/a'],
    ['AWS_SECRET_ACCESS_KEY=abc aws s3 ls', 'AWS_SECRET_ACCESS_KEY=••• aws s3 ls'],
    ['SECRET_KEY=abc run', 'SECRET_KEY=••• run'],
    ['curl -u me:pw https://x.dev', 'curl -u me:••• https://x.dev'],
    ['curl -ume:pw https://x.dev', 'curl -ume:••• https://x.dev'],
    ['curl --user "me:a b" https://x.dev', 'curl --user "me:•••" https://x.dev'],
    ['docker run -u 1000:1000 site', 'docker run -u 1000:1000 site'],
    ['pull --no-token main', 'pull --no-token main'],
    ["curl -H 'PRIVATE-TOKEN: abc' x.dev", "curl -H 'PRIVATE-TOKEN: •••' x.dev"],
    [
      'curl -H Authorization:abc https://x.dev && rm -rf build',
      'curl -H Authorization:••• https://x.dev && rm -rf build',
    ],
    ['psql --no-password -c x', 'psql --no-password -c x'],
    ['deploy --token abc --dry-run', 'deploy --token ••• --dry-run'],
    ["API_KEY='a b' make site", 'API_KEY=••• make site'],
    ['grep token src/a.ts', 'grep token src/a.ts'],
    ['echo password reset', 'echo password reset'],
  ])('%s', (command, shown) => {
    expect(withoutSecrets(command)).toBe(shown)
  })
})
