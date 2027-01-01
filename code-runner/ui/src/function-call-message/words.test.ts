import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { runFailure } from './run-words'
import { runnerRowSummary } from './words'

const RT = 'rt-3f9a2c1e-1111-4222-8333-444455556666'
const ok = (details: unknown) => ({ content: [], details })
const ended = (exit_code: number, stderr = '', stdout = '') =>
  ok({ exit_code, stdout, stderr, success: exit_code === 0, duration_ms: 1, result: null })
const error = (message: string) => ({ error: { kind: 'function_error', message } })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }

const words = (op: string, input: unknown, extra: Partial<FunctionCallMessage> = {}) =>
  runnerRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `code-runner::${op}`,
    input,
    output: ok({}),
    createdAt: 0,
    ...extra,
  })

describe('code-runner::run', () => {
  const run = { code: 'result = 1', lang: 'python' }

  it.each([
    ['done', { output: ended(0) }, { title: 'Ran Python code' }],
    ['running', { running: true, output: undefined }, { title: 'Running Python code' }],
    ['waiting', { pendingApproval: true, output: undefined }, { title: 'Run Python code' }],
    ['declined', { output: denied }, { title: 'Declined to run Python code' }],
    [
      'exited nonzero',
      { output: ended(1, 'ValueError: no pears\nTraceback (most recent call last):\n') },
      { title: 'Ran Python code', subtitle: 'exit 1', failed: true },
    ],
    [
      'out of time',
      { output: error('handler error: code-runner::timeout: execution exceeded its deadline') },
      { title: 'Failed to run Python code', subtitle: 'timed out', failed: true },
    ],
    [
      'killed over its memory',
      { output: error('code-runner::resource_exhausted: the runtime was killed') },
      { title: 'Failed to run Python code', subtitle: 'It ran into its limits', failed: true },
    ],
  ])('%s', (_, extra, summary) => {
    expect(words('run', run, extra)).toEqual(summary)
  })

  it('never shows a runtime id, whole or shortened', () => {
    const outputs = [error(`code-runner::expired: runtime ${RT} expired`), error(`lost ${RT}`), ended(1, `no ${RT}`)]
    for (const output of outputs) {
      // As `redactRuntimeIds` leaves it.
      const shortened = JSON.parse(JSON.stringify(output).replaceAll(RT, 'rt-3f9a…'))
      for (const shown of [output, shortened])
        expect(JSON.stringify(words('run', { ...run, runtime_id: RT }, { output: shown }))).not.toContain('rt-3f9a')
    }
  })

  it('says what the agent said it is for, and plainly what waits for approval', () => {
    const description = 'Count the pears'
    expect(words('run', run, { description, output: ended(1) })).toEqual({
      title: description,
      subtitle: 'exit 1',
      failed: true,
    })
    expect(words('run', run, { description, pendingApproval: true, output: undefined })?.title).toBe('Run Python code')
    expect(words('run', run, { description: ' ', output: ended(0) })?.title).toBe('Ran Python code')
  })

  it('leaves the code and what it printed to the opened row', () => {
    const code = 'sort("pears")'
    const states: Partial<FunctionCallMessage>[] = [
      { pendingApproval: true, output: undefined },
      { running: true, output: undefined },
      { output: undefined },
      { output: ended(0, 'pears', 'pears') },
      { output: ended(1, 'Error: pears', 'pears') },
      { output: error('code-runner::handler_error: pears') },
      { output: error('pears') },
    ]
    for (const state of states)
      expect(JSON.stringify(words('run', { code, lang: 'python' }, state))).not.toContain('pears')
  })

  it('has no words for a call it does not know', () => {
    expect(words('inject-guidance', { code: 'x' })).toBeNull()
  })
})

describe('functions', () => {
  it.each([
    ['register_function', { function_id: 'app::greet' }, { registered: true }, 'Added the function app::greet'],
    ['register_function', { function_id: 'app::greet' }, { registered: false }, 'Failed to add the function app::greet'],
    ['teardown', { namespace: 'app' }, { torn_down: true }, 'Removed the functions of app'],
    ['teardown', { runtime_id: RT }, { torn_down: true }, 'Closed a code runtime'],
    ['teardown', { runtime_id: RT }, { torn_down: false }, 'Failed to close a code runtime'],
  ])('%s %j', (op, input, details, title) => {
    expect(words(op, input, { output: ok(details) })).toEqual({
      title,
      ...(title.startsWith('Failed') ? { failed: true } : {}),
    })
  })

  it('says what goes too before the person agrees', () => {
    expect(words('teardown', { runtime_id: RT }, { pendingApproval: true, output: undefined })?.title).toBe(
      'Close a code runtime and remove its functions',
    )
  })

  it('found nothing where there was nothing', () => {
    const output = error('code-runner::runtime_not_found: no runtime is registered for namespace "app"')
    expect(words('teardown', { namespace: 'app::' }, { output })?.title).toBe('Found no functions of app to remove')
  })

  it('has no words without a name', () => {
    expect(words('register_function', { source: 'x' })).toBeNull()
    expect(words('teardown', {})).toBeNull()
  })
})

describe('runFailure', () => {
  it.each([
    [{ exit_code: 0 }, undefined],
    [{}, undefined],
    [{ exit_code: 0, success: false }, 'exit 0, but reported as failed'],
    [{ exit_code: null }, 'killed'],
    [{ exit_code: -1 }, 'killed'],
    [{ exit_code: null, timed_out: true }, 'timed out'],
    [{ exit_code: 3, stderr: 'no such file', stdout: 'bad flag' }, 'exit 3'],
  ])('%j', (output, line) => {
    expect(runFailure(output)).toBe(line)
  })
})
