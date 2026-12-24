import { expect, it } from 'vitest'
import { commandFailure } from './command-outcome'

const result = (details: unknown) => ({ content: [], details })

it.each([
  ['shell::exec', result({ exit_code: 0, timed_out: false }), null],
  ['shell::exec', result({ exit_code: 3, timed_out: false }), 'exit 3'],
  ['shell::exec', { exit_code: 3 }, 'exit 3'],
  ['shell::exec', result({ exit_code: null, timed_out: false }), 'killed'],
  ['shell::exec', result({ exit_code: 0, timed_out: true }), 'timed out'],
  ['shell::exec', undefined, null],
  ['sandbox::exec', result({ exit_code: 1 }), 'exit 1'],
  [
    'shell::status',
    result({ job: { status: 'running', exit_code: null } }),
    null,
  ],
  [
    'shell::status',
    result({ job: { status: 'failed', exit_code: 1 } }),
    'exit 1',
  ],
  [
    'shell::status',
    result({ job: { status: 'finished', exit_code: 0 } }),
    null,
  ],
  [
    'shell::status',
    result({ job: { status: 'failed', exit_code: null } }),
    'failed',
  ],
  ['code-runner::run', result({ exit_code: 1 }), 'exit 1'],
  ['garden::report', result({ exit_code: 3 }), null],
])('%s with %j: %s', (functionId, output, expected) => {
  expect(commandFailure({ functionId, output })).toBe(expected)
})
