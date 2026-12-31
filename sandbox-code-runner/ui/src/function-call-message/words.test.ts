import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { runnerRowSummary } from './words'

const RT = 'rt-3f9a2c1e-1111-4222-8333-444455556666'
const ok = (details: unknown) => ({ content: [], details })
const error = (message: string) => ({ error: { kind: 'function_error', message } })

const words = (op: string, input: unknown, extra: Partial<FunctionCallMessage> = {}) =>
  runnerRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `sandbox-code-runner::${op}`,
    input,
    output: ok({}),
    createdAt: 0,
    ...extra,
  })

describe('sandbox-code-runner', () => {
  const run = { code: 'x', lang: 'node' }

  it.each([
    ['done', { output: ok({ exit_code: 0, success: true }) }, { title: 'Ran JavaScript code in a sandbox' }],
    [
      'exited nonzero',
      { output: ok({ exit_code: 1, stderr: '/tmp/a.js:1\nTypeError: no pears', success: false }) },
      { title: 'Ran JavaScript code in a sandbox', subtitle: 'exit 1', failed: true },
    ],
    [
      'killed',
      { output: ok({ exit_code: -1, stderr: '', success: false }) },
      { title: 'Ran JavaScript code in a sandbox', subtitle: 'killed', failed: true },
    ],
    [
      'out of time',
      { output: error('sandbox-code-runner::timeout: execution exceeded its deadline') },
      { title: 'Failed to run JavaScript code in a sandbox', subtitle: 'timed out', failed: true },
    ],
    [
      'gone',
      { output: error(`sandbox-code-runner::expired: runtime ${RT} expired`) },
      {
        title: 'Failed to run JavaScript code in a sandbox',
        subtitle: 'That code runtime is gone',
        failed: true,
      },
    ],
  ])('a run: %s', (_, extra, summary) => {
    expect(words('run', run, extra)).toEqual(summary)
  })

  it('words the other calls', () => {
    expect(words('register_function', { function_id: 'app::greet' })?.title).toBe('Added the function app::greet')
    expect(words('teardown', { namespace: 'app::' })?.title).toBe('Removed the functions of app')
    expect(words('list_runtimes', {})?.title).toBe('Listed code runtimes')
    expect(words('run', run, { description: 'Count the pears' })?.title).toBe('Count the pears')
  })
})
