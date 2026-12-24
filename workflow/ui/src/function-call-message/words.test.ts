import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { createWorkflowWordsRenderer, workflowRowSummary } from './words'

const ok = (details: unknown) => ({ content: [{ type: 'text', text: '…' }], details })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }
/** A result the page has not loaded. */
const unread = { content: [], details: null }

const words = (functionId: string, input: unknown, output?: unknown, extra: Partial<FunctionCallMessage> = {}) =>
  workflowRowSummary({ id: 'm', role: 'function-call', functionId, input, output, createdAt: 0, ...extra })

const run = { run_id: 'r_1' }

describe('workflow::start', () => {
  const input = { title: 'Review the PR', nodes: { read: {}, write: {} } }

  it('names the workflow, in the tense of the call', () => {
    const title = (output?: unknown, extra = {}) => words('workflow::start', input, output, extra)?.title
    expect(title(ok(run))).toBe('Started the workflow Review the PR')
    expect(title(undefined, { running: true })).toBe('Starting the workflow Review the PR')
    expect(title({ error: 'bad' })).toBe('Failed to start the workflow Review the PR')
    expect(title(denied)).toBe('Declined to start the workflow Review the PR')
  })

  it('counts the steps of one without a title, once they are all written', () => {
    const untitled = { nodes: input.nodes }
    expect(words('workflow::start', untitled, ok(run))?.title).toBe('Started a workflow with 2 steps')
    expect(words('workflow::start', untitled, undefined, { running: true })?.title).toBe('Starting a workflow')
  })
})

describe('workflow::status', () => {
  const status = (more: object) => words('workflow::status', run, ok({ ...run, title: 'Review', nodes: {}, ...more }))

  it.each([
    [{ status: 'completed' }, { title: 'Checked the workflow Review, which has finished' }],
    [{ status: 'awaiting_nodes' }, { title: 'Checked the workflow Review, which is still running' }],
    [{ status: 'running', paused: true }, { title: 'Checked the workflow Review, which is paused' }],
    [{ status: 'cancelled' }, { title: 'Checked the workflow Review, which was stopped' }],
    [
      { status: 'failed', result_error: 'refused by https://u:p@ai.test/v1?key=s3cret' },
      {
        title: 'Checked the workflow Review, which failed',
        subtitle: 'refused by https://ai.test/v1',
        failed: true,
      },
    ],
    [
      { status: 'failed', node_errors: { read: 'timed out' } },
      { title: 'Checked the workflow Review, which failed', subtitle: 'timed out', failed: true },
    ],
    [
      { status: 'completed', acceptance: { state: 'not_accepted', unmet: ['the review said no'] } },
      {
        title: 'Checked the workflow Review, which finished but was not accepted',
        subtitle: 'the review said no',
        failed: true,
      },
    ],
    [
      { status: 'completed', nodes: { a: 'done', b: 'failed' } },
      { title: 'Checked the workflow Review, which has finished', subtitle: '1 of 2 steps failed' },
    ],
  ])('says how the run is doing: %j', (more, expected) => {
    expect(status(more)).toEqual(expected)
  })

  it('tells a run that is not there from a result that is not loaded', () => {
    expect(words('workflow::status', run, ok(null))?.title).toBe('Found no such workflow')
    expect(words('workflow::status', run, unread)).toEqual({ title: 'Checked a workflow' })
  })
})

it.each([
  ['workflow::stop', run, { stopping: true }, 'Asked to stop a workflow'],
  ['workflow::stop', run, { stopping: false }, 'Found no running workflow to stop'],
  ['workflow::pause', run, { paused: true }, 'Paused a workflow'],
  ['workflow::resume', run, { paused: false }, 'Resumed a workflow'],
  ['workflow::skip', { node: 'read' }, { skipped: ['read'] }, 'Skipped the step read of a workflow'],
  ['workflow::node-result', { node_uid: 'read' }, { result: 1 }, 'Read the result of the step read'],
  ['workflow::node-result', { uid: 'read' }, { result: null }, 'Found no result of the step read'],
  ['workflow::list', {}, { runs: [run] }, 'Listed 1 workflow'],
  ['workflow::list', {}, { runs: [] }, 'Found no workflows of this chat'],
  ['workflow-result::submit', {}, { accepted: true, node: 'read' }, 'Handed in the result of the step read'],
])('%s %j %j', (id, input, output, title) => {
  expect(words(id, input, ok(output))?.title).toBe(title)
})

it('a limit that waits for approval names the new amounts', () => {
  const raise = (limits: object) =>
    words('workflow::objective::raise', { objective: 'launch', ...limits }, undefined, { pendingApproval: true })
  expect(raise({ max_total_tokens: 2_000_000, max_cost_usd: 20 })?.title).toBe(
    'Raise the limit of launch to $20, 2,000,000 tokens',
  )
  // This one may go down.
  expect(raise({ max_parallel: 4 })?.title).toBe('Set the limit of launch to 4 model calls at once')
  expect(raise({})).toBeNull()
})

it('has no words without the thing, for an internal call, or for a card it does not draw', () => {
  expect(words('workflow::skip', undefined)).toBeNull()
  expect(words('workflow::node-result', run)).toBeNull()
  expect(words('workflow::tick', run, ok({}))).toBeNull()
  const renderer = createWorkflowWordsRenderer()
  expect(renderer.isMatch('workflow::list')).toBe(true)
  // The cards' renderer has this one.
  expect(renderer.isMatch('workflow::status')).toBe(false)
})
