import { describe, expect, it } from 'vitest'
import {
  ANTIGRAVITY_OK,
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

describe('rowSummary', () => {
  it('a claude command with its description', () => {
    const summary = rowSummary(CLAUDE_FAILED)
    expect(summary?.title).toBe('Poll the add operation until it finishes')
    expect(summary?.subtitle?.startsWith('exit 1 · for i in ')).toBe(true)
    expect(summary?.subtitle?.length).toBeLessThanOrEqual(160 + 9)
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

  it('a failed call with no code says failed', () => {
    expect(rowSummary(CLAUDE_REFUSED)?.subtitle?.startsWith('failed · ')).toBe(true)
  })

  it('a running command has no outcome', () => {
    const summary = rowSummary({ ...CLAUDE_FAILED, running: true, output: undefined })
    expect(summary?.subtitle).not.toMatch(/exit|failed/)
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
    expect(rowSummary({ ...OPENCODE_EDIT, output: errOutput('no') })?.subtitle).toBe('/work/o/hello.txt · failed')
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
