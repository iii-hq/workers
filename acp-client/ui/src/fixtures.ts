/**
 * Test-only fixtures, in the shape the acp-client worker writes to the
 * transcript and the console hands to a renderer. Copied from real Claude
 * Code, Antigravity and OpenCode sessions, local paths replaced by /work/….
 * Only tests import this module, so the build never bundles it.
 */

import type { FunctionCallMessage } from '@iii-dev/console-ui'

/** A success, as the console maps `is_error: false`. */
export function okOutput(text: string): unknown {
  return { content: [{ type: 'text', text }], details: null }
}

/** A failure, as the console maps `is_error: true`. */
export function errOutput(text: string): unknown {
  return {
    error: {
      kind: 'function_error',
      message: text.replace(/\s+/g, ' ').trim(),
      details: null,
      content: [{ type: 'text', text }],
    },
  }
}

export function call(
  functionId: string,
  input: unknown,
  output: unknown,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage {
  return { id: 'm1', role: 'function-call', functionId, input, output, running: false, createdAt: 0, ...extra }
}

const POLL = 'for i in $(seq 1 60); do iii call compose::operation operation_id=x; sleep 3; done'

export const CLAUDE_FAILED = call(
  'agent::execute',
  {
    input: { command: POLL, description: 'Poll the add operation until it finishes', dangerouslyDisableSandbox: true },
    kind: 'execute',
    title: POLL,
  },
  errOutput('```\nExit code 1\n{\n  "completed": 3\n}\n```'),
)

const CLAUDE_OK_INPUT = {
  input: { command: 'iii call engine::workers::list', description: 'List connected iii workers' },
  kind: 'execute',
  title: 'iii call engine::workers::list',
}

export const CLAUDE_OK = call('agent::execute', CLAUDE_OK_INPUT, okOutput('```console\n{\n  "workers": []\n}\n```'))

export const CLAUDE_REFUSED = call(
  'agent::execute',
  CLAUDE_OK_INPUT,
  errOutput("```\nThe user doesn't want to proceed with this tool use.\n```"),
)

export const ANTIGRAVITY_TEXT =
  'Created At: 2026-12-04T12:56:54-03:00\nCompleted At: 2026-12-04T12:56:55-03:00\nCommand exited with code 0.\n\nCommand output:\n{\r\n  "workers": []\r\n}\r\n'

export const ANTIGRAVITY_OK = call(
  'agent::execute',
  {
    input: {
      CommandLine: 'iii call engine::workers::list',
      WaitMsBeforeAsync: 10000,
      toolSummary: 'List connected iii workers',
    },
    kind: 'execute',
    title: 'iii call engine::workers::list',
  },
  okOutput(ANTIGRAVITY_TEXT),
)

export const OPENCODE_EDIT = call(
  'agent::edit',
  { input: { content: 'oi\n', path: '/work/o/hello.txt' }, kind: 'edit', locations: [], title: 'write' },
  okOutput('Created file successfully: hello.txt'),
)

export const OPENCODE_SHELL = call(
  'agent::other',
  {
    input: { code: 'cat hello.txt && ls -l hello.txt', language: 'shell' },
    kind: 'other',
    locations: [],
    title: 'ctx_execute',
  },
  okOutput('oi\n-rw-r--r-- 1 me me 3 Dec  4 12:00 hello.txt'),
)

export const OPENCODE_CODE = call(
  'agent::other',
  {
    input: { code: 'const r = await search({ query: "todo" });\nreturn r;' },
    kind: 'other',
    locations: [],
    title: 'execute',
  },
  okOutput('{"items":[],"remaining":0,"next":null}'),
)

export const OPENCODE_BATCH = call(
  'agent::other',
  {
    input: { commands: ['iii call engine::workers::list', 'x'], queries: ['w'] },
    kind: 'other',
    locations: [],
    title: 'ctx_batch',
  },
  okOutput('## w\n{}'),
)

export const IMAGE_TEXT = '[{"source":{"data":"iVBOR","media_type":"image/png","type":"base64"},"type":"image"}]'

export const PLAN_TEXT = 'Plan: 1 of 4 done\n[x] Read the code\n[>] Write the test\n[ ] Run it\n[?] Ship'

export const PLAN = call('agent::plan', { title: 'Plan', kind: 'plan' }, okOutput(PLAN_TEXT))

const ODD_KINDS = [
  'read',
  'edit',
  'delete',
  'move',
  'search',
  'execute',
  'think',
  'fetch',
  'switch_mode',
  'other',
  'plan',
]
const ODD_INPUTS: unknown[] = [
  {},
  { input: 5 },
  { title: 7, kind: [], locations: 'x' },
  { input: { command: {} } },
  { locations: [null, { path: 3 }, { path: 'a', line: 'x' }] },
]
const ODD_OUTPUTS: unknown[] = [{ content: [] }, { content: [{ type: 'text', text: 5 }] }, { error: { content: [] } }]

/** Every kind crossed with input and output shapes no agent should send. */
export const ODD_CALLS: FunctionCallMessage[] = ODD_KINDS.flatMap((kind) =>
  ODD_INPUTS.flatMap((input) => ODD_OUTPUTS.map((output) => call(`agent::${kind}`, input, output))),
)
