import { describe, expect, it } from 'vitest'
import {
  ANTIGRAVITY_OK,
  ANTIGRAVITY_TEXT,
  CLAUDE_FAILED,
  CLAUDE_OK,
  CLAUDE_REFUSED,
  call,
  errOutput,
  ODD_CALLS,
  OPENCODE_BATCH,
  OPENCODE_CODE,
  OPENCODE_EDIT,
  OPENCODE_SHELL,
  okOutput,
  PLAN,
} from './fixtures'
import { rowSummary } from './summary'

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/

describe('rowSummary', () => {
  it('a claude command with its description', () => {
    const summary = rowSummary(CLAUDE_FAILED)
    expect(summary?.title).toBe('Poll the add operation until it finishes')
    expect(summary?.subtitle).toBe('exit 1')
  })

  it('the whole row line is cut at 160 by the worker, an emoji kept whole', () => {
    // The emoji's high half falls on the 159th unit of `failed · <path>`.
    const path = `/work/${'p'.repeat(143)}😀${'p'.repeat(100)}`
    const read = rowSummary(
      call('agent::read', { input: { file_path: path }, kind: 'read', title: 'Read' }, errOutput('no such file')),
    )
    expect(read?.subtitle?.length).toBeLessThanOrEqual(160)
    expect(read?.subtitle?.endsWith('…')).toBe(true)
    expect(read?.subtitle).not.toMatch(LONE_SURROGATE)
    expect(read?.subtitle?.startsWith('failed · /work/ppp')).toBe(true)
  })

  it('a command with no description is just that', () => {
    const summary = rowSummary(
      call('agent::execute', { input: { command: 'ls' }, kind: 'execute', title: 'ls' }, okOutput('a')),
    )
    expect(summary).toEqual({ title: 'Ran a command' })
    expect(summary).not.toHaveProperty('subtitle')
  })

  it("a newer claude cli's command_description", () => {
    const summary = rowSummary(
      call(
        'agent::execute',
        { input: { command: 'ls', command_description: 'List files' }, kind: 'execute', title: 'ls' },
        okOutput('a'),
      ),
    )
    expect(summary).toEqual({ title: 'List files' })
  })

  it("opencode's shell code is a command", () => {
    expect(rowSummary(OPENCODE_SHELL)).toEqual({ title: 'Ran a command' })
  })

  it("antigravity's summary and code", () => {
    expect(rowSummary(ANTIGRAVITY_OK)).toEqual({
      title: 'List connected iii workers',
      subtitle: 'exit 0',
    })
  })

  it('a command that exited nonzero says the call failed, a zero exit does not', () => {
    // Antigravity reports a failed command as a completed tool call.
    const failed = rowSummary({
      ...ANTIGRAVITY_OK,
      output: okOutput(ANTIGRAVITY_TEXT.replace('code 0.', 'code 1.')),
    })
    expect(failed).toEqual({
      title: 'List connected iii workers',
      subtitle: 'exit 1',
      failed: true,
    })
    expect(rowSummary(CLAUDE_FAILED)?.failed).toBe(true)
    expect(rowSummary(ANTIGRAVITY_OK)).not.toHaveProperty('failed')
    expect(rowSummary({ ...CLAUDE_FAILED, running: true })).not.toHaveProperty('failed')
  })

  it('a failed call with no code says failed', () => {
    expect(rowSummary(CLAUDE_REFUSED)?.subtitle).toBe('failed')
  })

  it('a running command has no outcome', () => {
    // An earlier output still on the message is not read while it runs.
    expect(rowSummary({ ...CLAUDE_FAILED, running: true })).not.toHaveProperty('subtitle')
    expect(rowSummary({ ...CLAUDE_OK, running: true, output: undefined })).not.toHaveProperty('subtitle')
    const bare = call('agent::execute', { input: { command: 'ls' }, kind: 'execute', title: 'ls' }, undefined)
    expect(rowSummary({ ...bare, running: true })).toEqual({ title: 'Running a command' })
  })

  it("the plan's count", () => {
    expect(rowSummary(PLAN)).toEqual({ title: 'Plan', subtitle: '1 of 4 done' })
    expect(rowSummary({ ...PLAN, output: okOutput('The plan is empty.') })).toEqual({
      title: 'Plan',
      subtitle: 'empty',
    })
    expect(rowSummary({ ...PLAN, output: undefined })).toEqual({ title: 'Plan' })
    expect(rowSummary({ ...PLAN, output: okOutput('Something else') })).toBeNull()
  })

  it('other tools name their title and target', () => {
    expect(rowSummary(OPENCODE_EDIT)).toEqual({ title: 'write', subtitle: '/work/o/hello.txt' })
    expect(JSON.stringify(rowSummary(OPENCODE_CODE))).not.toContain('todo')
    expect(JSON.stringify(rowSummary(OPENCODE_BATCH))).not.toContain('iii call')
    expect(rowSummary({ ...OPENCODE_EDIT, output: errOutput('no') })?.subtitle).toBe('failed · /work/o/hello.txt')
    expect(
      rowSummary(call('agent::read', { kind: 'read', title: '', locations: [{ path: '/a' }] }, okOutput('x'))),
    ).toEqual({ title: 'read', subtitle: '/a' })
    // A target equal to the title is left out.
    expect(
      rowSummary(
        call('agent::fetch', { kind: 'fetch', title: 'https://x', input: { url: 'https://x' } }, okOutput('')),
      ),
    ).toEqual({ title: 'https://x' })
  })

  it('leaves what was looked for or run to the opened row', () => {
    const calls = [
      call('agent::search', { kind: 'search', title: 'grep pears', input: { pattern: 'pears' } }, okOutput('pears')),
      call('agent::fetch', { kind: 'fetch', title: 'https://x.dev/a?key=pears', input: { url: 'https://x.dev/a?key=pears' } }, okOutput('')),
      call('agent::execute', { kind: 'execute', title: 'sort pears', input: { command: 'sort pears' } }, errOutput('Exit code 1\npears')),
    ]
    for (const message of calls) expect(JSON.stringify(rowSummary(message))).not.toContain('pears')
    expect(rowSummary(calls[1])).toEqual({ title: 'fetch', subtitle: 'https://x.dev/a' })
  })

  it('odd data gives null or a summary, never a throw', () => {
    for (const message of ODD_CALLS) {
      for (const m of [message, { ...message, running: true, output: undefined }]) {
        const summary = rowSummary(m)
        if (summary !== null) expect(summary.title.trim()).not.toBe('')
      }
    }
  })
})
