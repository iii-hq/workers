/**
 * The words on the row of a `workflow::*` call: which run or step it was and what became of it. Read loosely: the
 * arguments may still be streaming in, and a shape nobody knows only costs the words. No links: the worker has no
 * page, its runs live in the Context panel of the chat that started them.
 */

import type { FunctionCallMessage, FunctionCallRenderer, FunctionCallRowSummary, Host } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>
type Words = FunctionCallRowSummary | null

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined
const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? '' : 's'}`

/** A provider's error can name its address, key and all. */
const withoutQueries = (reason: string) =>
  reason.replace(/(https?:\/\/)(?:[^\s/@]+@)?([^\s?#"'<>)]*)(?:[?#][^\s"'<>)]*)?/gi, '$1$2')

/** A run by its title. Its id says nothing to a person. */
const workflowName = (title: unknown) => {
  const name = text(title)
  return name ? `the workflow ${name}` : 'a workflow'
}

const RUN_STATE: Record<string, string> = {
  completed: 'which has finished',
  failed: 'which failed',
  cancelled: 'which was stopped',
  running: 'which is still running',
  awaiting_nodes: 'which is still running',
}

/** The worker answers `null` for a run it does not know. A result the page has not loaded is `null` too, but has
    no content. */
function answeredNull(output: unknown): boolean {
  if (output === null) return true
  const { content, details } = fields(output)
  return details === null && Array.isArray(content) && content.length > 0
}

/** The call only asked: what the row has to say is how the run is doing. */
function statusWords(message: FunctionCallMessage, output: Fields): Words {
  const forms: ActionForms = ['check', 'checking', 'checked']
  const state = callState(message)
  if (state === 'done' && answeredNull(message.output))
    return { title: 'Found no such workflow', subtitle: 'A run is forgotten some time after it ends' }
  const name = workflowName(output.title)
  const status = text(output.status) ?? ''
  const doing = RUN_STATE[status]
  if (state !== 'done' || !doing) return { title: actionTitle(state, forms, name) }

  const acceptance = fields(output.acceptance)
  if (status === 'completed' && acceptance.state === 'not_accepted') {
    const unmet = list(acceptance.unmet).flatMap((rule) => text(rule) ?? [])
    return {
      title: actionTitle(state, forms, `${name}, which finished but was not accepted`),
      ...(unmet.length > 0 ? { subtitle: unmet.join('; ') } : {}),
      failed: true,
    }
  }

  const live = status === 'running' || status === 'awaiting_nodes'
  const title = actionTitle(state, forms, `${name}, ${live && output.paused === true ? 'which is paused' : doing}`)
  if (status === 'failed') {
    const reason = text(output.result_error) ?? Object.values(fields(output.node_errors)).map(text).find(Boolean)
    return { title, ...(reason ? { subtitle: withoutQueries(reason) } : {}), failed: true }
  }
  // A run can go on, and finish, without a step that failed.
  const steps = Object.values(fields(output.nodes))
  const failed = steps.filter((step) => step === 'failed').length
  return failed > 0 ? { title, subtitle: `${failed} of ${plural(steps.length, 'step')} failed` } : { title }
}

/** The new limits, which are what a person approves. */
function raiseWords(message: FunctionCallMessage, input: Fields): Words {
  const objective = text(input.objective)
  const amount = (value: unknown) =>
    typeof value === 'number' ? value.toLocaleString('en-US', { maximumFractionDigits: 6 }) : undefined
  const [cost, tokens, parallel] = [input.max_cost_usd, input.max_total_tokens, input.max_parallel].map(amount)
  const limits = [cost && `$${cost}`, tokens && `${tokens} tokens`, parallel && `${parallel} model calls at once`]
    .filter(Boolean)
    .join(', ')
  if (!objective || !limits) return null
  // Only the parallel limit may also go down.
  const forms: ActionForms = parallel ? ['set', 'setting', 'set'] : ['raise', 'raising', 'raised']
  return { title: actionTitle(callState(message), forms, `the limit of ${objective} to ${limits}`) }
}

export function workflowRowSummary(message: FunctionCallMessage): Words {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const say = (forms: ActionForms, thing: string) => ({ title: actionTitle(state, forms, thing) })
  switch (message.functionId) {
    case 'workflow::start': {
      const steps = Object.keys(fields(input.nodes)).length
      // The steps are only counted once they are all written.
      const size = !text(input.title) && steps > 0 && !message.running ? ` with ${plural(steps, 'step')}` : ''
      return say(['start', 'starting', 'started'], `${workflowName(input.title)}${size}`)
    }
    case 'workflow::status':
      return statusWords(message, output)
    case 'workflow::stop':
      return state === 'done' && output.stopping === false
        ? { title: 'Found no running workflow to stop', subtitle: 'It had already ended, or there is no such run' }
        : // It answers before the run has ended.
          say(['stop', 'stopping', 'asked to stop'], 'a workflow')
    case 'workflow::pause':
      return say(['pause', 'pausing', 'paused'], 'a workflow')
    case 'workflow::resume':
      return say(['resume', 'resuming', 'resumed'], 'a workflow')
    case 'workflow::skip': {
      const step = text(input.node)
      return step ? say(['skip', 'skipping', 'skipped'], `the step ${step} of a workflow`) : null
    }
    case 'workflow::node-result': {
      const step = text(input.node_uid) ?? text(input.uid)
      if (!step) return null
      return state === 'done' && output.result === null
        ? { title: `Found no result of the step ${step}`, subtitle: 'It is not done, or there is no such step' }
        : say(['read', 'reading', 'read'], `the result of the step ${step}`)
    }
    case 'workflow::list': {
      const runs = state === 'done' && Array.isArray(output.runs) ? output.runs.length : undefined
      return runs === 0
        ? { title: 'Found no workflows of this chat' }
        : say(['list', 'listing', 'listed'], runs === undefined ? 'workflows' : plural(runs, 'workflow'))
    }
    case 'workflow::objective::raise':
      return raiseWords(message, input)
    case 'workflow-result::submit': {
      const step = text(output.node)
      return say(['hand in', 'handing in', 'handed in'], step ? `the result of the step ${step}` : "the step's result")
    }
    // The internal calls (tick, sweep, advance) are nobody's action.
    default:
      return null
  }
}

// Calls the cards' renderer does not claim: claiming them there would also change their label.
const WORDS_ONLY = ['workflow::list', 'workflow::objective::raise', 'workflow-result::submit']

/** Words for those calls; the console keeps drawing them. */
export function createWorkflowWordsRenderer(): FunctionCallRenderer {
  return {
    id: 'workflow/page.js#words',
    isMatch: (functionId) => WORDS_ONLY.includes(functionId),
    tryRender: () => null,
    rowSummary: workflowRowSummary,
  }
}

export function registerWorkflowWords(host: Host): () => void {
  return host.functionCalls.register(createWorkflowWordsRenderer())
}
