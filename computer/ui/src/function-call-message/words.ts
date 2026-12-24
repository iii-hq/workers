/**
 * The words on the row of a `computer::*` call: what was done on the desktop,
 * in the tense of the call. Never what was typed, and never a run's goal: both
 * can be private, and the worker itself tells nobody else. A session is no
 * link either: agents stop theirs, and the page would then show another one.
 *
 * No relative import: the test runs this file straight through node.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, type CallState, callState } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>
type Words = FunctionCallRowSummary | null

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

interface Call {
  state: CallState
  input: Fields
  output: Fields
}

const say = ({ state }: Call, forms: ActionForms, thing: string) => ({ title: actionTitle(state, forms, thing) })

const LIST: ActionForms = ['list', 'listing', 'listed']
const PRESS: ActionForms = ['press', 'pressing', 'pressed']
const READ: ActionForms = ['read', 'reading', 'read']

const HELD = /^(ctrl|control|alt|option|shift|cmd|command|super|meta|win|altgr|fn)$/i
const NAMED =
  /^(enter|return|esc|escape|tab|backspace|delete|del|insert|(arrow)?(up|down|left|right)|home|end|page(up|down)|pg(up|dn)|menu|pause|printscreen|f\d{1,2})$/i

/** The keys by name, or `a key` when they type characters: those can be a
    password (`Press::of` in typed.rs draws the same line). */
function keyNames(value: unknown): string {
  const keys = list(value).filter((key): key is string => typeof key === 'string')
  const has = (names: RegExp) => keys.some((key) => names.test(key))
  const shortcut = has(/^(ctrl|control|cmd|command|super|meta|win)$/i) && !has(/^(alt|option|altgr)$/i)
  const told = (key: string) => HELD.test(key) || NAMED.test(key) || (shortcut && [...key].length === 1)
  return keys.length > 0 && keys.length <= 8 && keys.every(told) ? keys.join('+') : 'a key'
}

/** The element's name, which the answer gives as `(button "Save")`. */
function elementName(detail: unknown): string | undefined {
  const quoted = /^dispatched \w+ on \S+ \(\w+ ("(?:[^"\\]|\\.)*")\)/.exec(text(detail) ?? '')?.[1]
  if (!quoted) return undefined
  try {
    return text(JSON.parse(quoted))
  } catch {
    return undefined
  }
}

function actWords(call: Call): Words {
  const { input, output, state } = call
  const name = state === 'done' ? elementName(output.detail) : undefined
  const element = name ? `“${name}”` : 'a control on the screen'
  switch (input.action) {
    case 'click':
    case 'left_click':
      return say(call, ['click', 'clicking', 'clicked'], 'on the screen')
    case 'right_click':
      return say(call, ['right-click', 'right-clicking', 'right-clicked'], 'on the screen')
    case 'double_click':
      return say(call, ['double-click', 'double-clicking', 'double-clicked'], 'on the screen')
    case 'move':
    case 'move_cursor':
      return say(call, ['move', 'moving', 'moved'], 'the pointer')
    case 'drag':
      return say(call, ['drag', 'dragging', 'dragged'], 'something on the screen')
    case 'scroll': {
      const { scroll_x: x, scroll_y: y } = input
      const way =
        typeof y === 'number' && y !== 0 ? (y < 0 ? 'up' : 'down') : typeof x === 'number' && x !== 0 ? 'sideways' : 'down'
      // A finger's drag says how far in another field.
      return say(call, ['scroll', 'scrolling', 'scrolled'], input.scroll_px ? 'on the screen' : `${way} on the screen`)
    }
    case 'type':
      return say(call, ['type', 'typing', 'typed'], 'on the computer')
    case 'press':
    case 'hotkey':
    case 'key':
      return say(call, PRESS, keyNames(input.keys))
    case 'invoke':
      return say(call, PRESS, element)
    case 'toggle':
      return say(call, ['switch', 'switching', 'switched'], element)
    case 'select':
      return say(call, ['select', 'selecting', 'selected'], element)
    case 'set_value':
      // Without its name: some apps name a field after what is in it.
      return say(call, ['fill in', 'filling in', 'filled in'], 'a field on the screen')
    default:
      return null
  }
}

/** Why a run ended before its goal (`RunStatus` in run.rs). */
function runProblem(status: unknown): string | undefined {
  switch (status) {
    case 'blocked':
      return 'It found no way to go on'
    case 'stalled':
      return 'Nothing changed in the app any more'
    case 'max_steps':
      return 'It ran out of steps before it was done'
    case 'deadline':
      return 'It ran out of time before it was done'
    case 'interrupted':
      return 'It was interrupted, so what it did last is unknown'
    case 'judge_unavailable':
      return 'No judge was there to choose the steps'
    case 'needs_text':
      return 'It needs a text for a field'
    default:
      return undefined
  }
}

function runWords(call: Call): Words {
  const { input, output, state } = call
  if (!text(input.goal) && !text(input.answers)) return null
  const app = text(input.app_name) ?? 'an app'
  if (state === 'done' && output.status === 'running') return { title: `Started clicking and typing in ${app}` }
  const steps = list(output.steps)
  const count = Array.isArray(output.steps) ? `${steps.length || 'no'} ${steps.length === 1 ? 'step' : 'steps'}` : 'steps'
  // Approving a run approves every one of its actions.
  const forms: ActionForms = ['click and type', 'clicking and typing', `took ${count}`]
  const problem = state === 'done' ? runProblem(output.status) : undefined
  if (problem) {
    // An interrupted run may have done something that is not in its steps.
    const nothing = steps.length === 0 && output.status !== 'interrupted'
    return { title: actionTitle(nothing ? 'failed' : state, forms, `in ${app}`), subtitle: problem, failed: true }
  }
  const refused = steps.filter((step) => text(fields(step).error)).length
  return {
    ...say(call, forms, `in ${app}`),
    ...(state === 'done' && refused > 0
      ? { subtitle: `${refused} of ${steps.length} steps failed on the way` }
      : {}),
  }
}

function runStatusWords(call: Call): Words {
  const run = fields(call.output.run)
  if (call.state !== 'done') return say(call, ['check', 'checking', 'checked'], 'the work in an app')
  // Empty as well while the answer is not loaded: then nothing is claimed.
  if (!text(run.run)) return { title: 'Checked for work in an app' }
  const words = say(call, ['check', 'checking', 'checked'], `the work in ${text(run.app) ?? 'an app'}`)
  if (run.stage === 'running') return { ...words, subtitle: 'It is still at it' }
  const problem = runProblem(run.status)
  return problem ? { ...words, subtitle: problem, failed: true } : words
}

/** Where a session runs: this machine, a sandbox, or a host by its name. */
function computerName({ state, input, output }: Call): string {
  const endpoint = (state === 'done' ? text(output.endpoint) : undefined) ?? text(input.endpoint)
  if (endpoint === 'native' || input.native === true) return 'this machine'
  if (endpoint?.startsWith('sandbox:') || text(input.image)) return 'a new sandbox desktop'
  if (!endpoint) return 'a computer'
  try {
    const { host } = new URL(endpoint.includes('://') ? endpoint : `ws://${endpoint}`)
    return `the computer at ${host}`
  } catch {
    return 'a remote computer'
  }
}

function observeWords(call: Call, content: unknown[]): Words {
  const { input } = call
  if (input.include_a11y !== true) return say(call, ['take', 'taking', 'took'], 'a screenshot of the computer')
  const app = text(input.app_name)
  const words = say(call, READ, app ? `what ${app} shows` : 'what the screen shows')
  // With a picture, a tree nobody could read is only a line beside it.
  const unread = content.some((block) => text(fields(block).text)?.includes('a11y tree unavailable: '))
  return unread ? { ...words, subtitle: 'Only as a picture: the controls could not be read' } : words
}

function findWords(call: Call): Words {
  const { input, output, state } = call
  const selector = text(input.selector)
  if (!selector) return null
  // Only a name: a selector can also hold the value of a field.
  const name = [...selector.matchAll(/\[name[*^$]?=(?:'([^']+)'|"([^"]+)")\]/g)].at(-1)
  const what = name ? `“${name[1] ?? name[2]}”` : undefined
  const where = text(input.app_name) ? ` in ${text(input.app_name)}` : ' on the screen'
  if (state === 'done' && output.matches === 0)
    return {
      title: `Found ${what ? `no ${what}` : 'no such control'}${where}`,
      ...(output.truncated === true ? { subtitle: 'The search ended early, so it may still be there' } : {}),
    }
  return say(call, ['look for', 'looking for', 'looked for'], `${what ?? 'a control'}${where}`)
}

function listed(call: Call, found: unknown, one: string): Words {
  if (call.state !== 'done' || !Array.isArray(found)) return say(call, LIST, `${one}s`)
  if (found.length === 0) return { title: `Found no ${one}s` }
  return say(call, LIST, `${found.length} ${found.length === 1 ? one : `${one}s`}`)
}

export function computerRowSummary(message: FunctionCallMessage): Words {
  // A picture is an envelope itself, so the harness's makes it two.
  const answer = unwrapEnvelope(message.output)
  const call: Call = {
    state: callState(message),
    input: fields(unwrapEnvelope(message.input)),
    output: fields(unwrapEnvelope(answer)),
  }
  const { input, output, state } = call
  switch (message.functionId) {
    case 'computer::act':
      return actWords(call)
    case 'computer::run':
      return runWords(call)
    case 'computer::run::status':
      return runStatusWords(call)
    case 'computer::run::stop':
      return state === 'done' && output.was_running === false
        ? { title: 'Found no work in an app to stop' }
        : say(call, ['stop', 'stopping', 'stopped'], 'the work in an app')
    case 'computer::screenshot':
      return say(call, ['take', 'taking', 'took'], 'a screenshot of the computer')
    case 'computer::observe':
      return observeWords(call, [...list(fields(message.output).content), ...list(fields(answer).content)])
    case 'computer::find':
      return findWords(call)
    case 'computer::displays':
      return listed(call, output.displays, 'display')
    case 'computer::sessions::start':
      return say(call, ['take control of', 'taking control of', 'took control of'], computerName(call))
    case 'computer::sessions::list':
      return listed(call, output.sessions, 'controlled computer')
    case 'computer::sessions::stop':
      return state === 'done' && output.was_running === false
        ? { title: 'Found no computer to let go of', subtitle: 'Its session had already ended' }
        : say(call, ['let go of', 'letting go of', 'let go of'], 'a computer')
    case 'computer::sessions::rename': {
      if (typeof input.name !== 'string') return null
      const name = text(input.name)
      return name
        ? say(call, ['name', 'naming', 'named'], `a computer “${name}”`)
        : say(call, ['remove', 'removing', 'removed'], 'the name of a computer')
    }
    case 'computer::journal::list':
      return say(call, READ, 'what was done on the computers')
    case 'computer::journal::keep':
      if (input.enabled === false)
        return say(call, ['delete', 'deleting', 'deleted'], 'the record of what was done on the computers')
      return input.picture_days === 0
        ? say(call, ['delete', 'deleting', 'deleted'], 'the saved pictures of the computers')
        : say(call, ['change', 'changing', 'changed'], 'what is remembered of the computers')
    default:
      return null
  }
}
