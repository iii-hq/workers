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
    expect(summary?.subtitle?.startsWith('exit 1 · for i in ')).toBe(true)
    expect(summary?.subtitle?.length).toBeLessThanOrEqual(160)
  })

  it('the whole row line is cut at 160 by the worker, an emoji kept whole', () => {
    // The emoji's high half falls on the 159th unit of `exit 1 · <command>`.
    const command = `${'a'.repeat(149)}😀${'b'.repeat(100)}`
    const execute = rowSummary(
      call(
        'agent::execute',
        { input: { command, description: 'Long' }, kind: 'execute', title: command },
        errOutput('Exit code 1\nboom'),
      ),
    )
    const path = `/work/${'p'.repeat(200)}`
    const read = rowSummary(
      call('agent::read', { input: { file_path: path }, kind: 'read', title: 'Read' }, errOutput('no such file')),
    )
    for (const subtitle of [execute?.subtitle, read?.subtitle]) {
      expect(subtitle?.length).toBeLessThanOrEqual(160)
      expect(subtitle?.endsWith('…')).toBe(true)
      expect(subtitle).not.toMatch(LONE_SURROGATE)
    }
    expect(execute?.subtitle?.startsWith('exit 1 · aaa')).toBe(true)
    expect(read?.subtitle?.startsWith('failed · /work/ppp')).toBe(true)
  })

  it('a command with no description is the title', () => {
    const summary = rowSummary(
      call('agent::execute', { input: { command: 'ls' }, kind: 'execute', title: 'ls' }, okOutput('a')),
    )
    expect(summary).toEqual({ title: 'ls' })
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
    expect(summary).toEqual({ title: 'List files', subtitle: 'ls' })
  })

  it("opencode's shell code is a command", () => {
    expect(rowSummary(OPENCODE_SHELL)).toEqual({ title: 'cat hello.txt && ls -l hello.txt' })
  })

  it("antigravity's summary and code", () => {
    expect(rowSummary(ANTIGRAVITY_OK)).toEqual({
      title: 'List connected iii workers',
      subtitle: 'exit 0 · iii call engine::workers::list',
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
      subtitle: 'exit 1 · iii call engine::workers::list',
      failed: true,
    })
    expect(rowSummary(CLAUDE_FAILED)?.failed).toBe(true)
    expect(rowSummary(ANTIGRAVITY_OK)).not.toHaveProperty('failed')
    expect(rowSummary({ ...CLAUDE_FAILED, running: true })).not.toHaveProperty('failed')
  })

  it('a failed call with no code says failed', () => {
    expect(rowSummary(CLAUDE_REFUSED)?.subtitle?.startsWith('failed · ')).toBe(true)
  })

  it('a running command has no outcome', () => {
    // An earlier output still on the message is not read while it runs.
    expect(rowSummary({ ...CLAUDE_FAILED, running: true })?.subtitle).toBe(
      'for i in $(seq 1 60); do iii call compose::operation operation_id=x; sleep 3; done',
    )
    expect(rowSummary({ ...CLAUDE_OK, running: true, output: undefined })?.subtitle).toBe(
      'iii call engine::workers::list',
    )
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
    expect(rowSummary(OPENCODE_CODE)?.subtitle).toBe('const r = await search({ query: "todo" });')
    expect(rowSummary(OPENCODE_BATCH)?.subtitle).toBe('iii call engine::workers::list')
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

  it('odd data gives null or a summary, never a throw', () => {
    for (const message of ODD_CALLS) {
      for (const m of [message, { ...message, running: true, output: undefined }]) {
        const summary = rowSummary(m)
        if (summary !== null) expect(summary.title.trim()).not.toBe('')
      }
    }
  })
})
