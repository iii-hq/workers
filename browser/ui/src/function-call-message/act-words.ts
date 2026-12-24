/**
 * The words for what an agent does on a page: one action (`browser::act`) or
 * a whole run of them (`browser::run`). Never what was typed or chosen, and
 * never a run's goal, which may spell out the values for the fields.
 */

import type { FunctionCallRowSummary } from '@iii-dev/console-ui'
import type { ActionForms } from '@iii-dev/console-ui/row-words'
import { type Call, fields, list, pageLink, pageName, reasonLine, say, text } from './row'

type Words = FunctionCallRowSummary | null

/** The names `press` takes (`key_spec` in act.rs). Any other text in there
    may be something that was meant to be typed. */
const KEYS: Record<string, string> = {
  Enter: 'Enter',
  Tab: 'Tab',
  Escape: 'Escape',
  Backspace: 'Backspace',
  Delete: 'Delete',
  ArrowUp: 'the up arrow',
  ArrowDown: 'the down arrow',
  ArrowLeft: 'the left arrow',
  ArrowRight: 'the right arrow',
  Home: 'Home',
  End: 'End',
  PageUp: 'Page Up',
  PageDown: 'Page Down',
}

function clickForms({ button, click_count: count }: Call['input']): ActionForms {
  const kind =
    button === 'right' ? 'right-' : button === 'middle' ? 'middle-' : count === 2 ? 'double-' : count === 3 ? 'triple-' : ''
  return [`${kind}click`, `${kind}clicking`, `${kind}clicked`]
}

function scrolled({ delta_x: x, delta_y: y }: Call['input']): string {
  if (typeof y === 'number' && y !== 0) return y < 0 ? 'up the page' : 'down the page'
  return typeof x === 'number' && x !== 0 ? 'the page sideways' : 'down the page'
}

/** The worker's reason in short, without the option or key it repeats. */
function actReason(call: Call): string | undefined {
  const { reason } = call
  if (!reason) return undefined
  if (/no enabled option matches/.test(reason)) return 'The list has no such option'
  if (/unsupported key/.test(reason)) return 'The browser knows no such key'
  return /refused: (.+?)\. Re-read the page/.exec(reason)?.[1] ?? reason
}

export function actWords(read: Call): Words {
  const call = { ...read, reason: actReason(read) }
  const { input } = call
  switch (input.action) {
    case 'click':
      return say(call, clickForms(input), 'on the page')
    case 'hover':
      return say(call, ['point', 'pointing', 'pointed'], 'at something on the page')
    case 'type':
      // An empty text empties a field, if there was one to empty; while it
      // streams in it may still grow.
      if (input.text !== '' || call.state === 'running') return say(call, ['type', 'typing', 'typed'], 'into the page')
      if (call.state === 'done' && !text(call.output.detail)?.startsWith('replaced'))
        return { title: 'Typed nothing into the page' }
      return say(call, ['empty', 'emptying', 'emptied'], 'a field on the page')
    case 'select':
      return say(call, ['choose', 'choosing', 'chose'], 'an option on the page')
    case 'press':
      return say(
        call,
        ['press', 'pressing', 'pressed'],
        (Object.hasOwn(KEYS, String(input.key)) && KEYS[String(input.key)]) || 'a key',
      )
    case 'scroll':
      return say(call, ['scroll', 'scrolling', 'scrolled'], scrolled(input))
    case 'drag':
      return say(call, ['drag', 'dragging', 'dragged'], 'something on the page')
    default:
      return null
  }
}

/** Why a run ended before its goal (`RunStatus` in run.rs). */
function runProblem(output: Call['output']): string | undefined {
  switch (output.status) {
    case 'blocked':
      return 'It found no way to go on'
    case 'stalled':
      return 'Nothing changed on the page any more'
    case 'needs_text': {
      const label = reasonLine(fields(output.needs_text).label)
      return label ? `It needs a text for “${label}”` : 'It needs a text for a field'
    }
    case 'max_steps':
      return 'It ran out of steps before it was done'
    case 'deadline':
      return 'It ran out of time before it was done'
    case 'judge_unavailable':
      return 'No judge was there to choose the steps'
    default:
      return undefined
  }
}

export function runWords(call: Call): Words {
  const { input, output } = call
  if (!text(input.goal)) return null
  const steps = list(output.steps)
  const refused = steps.filter((step) => text(fields(step).error)).length
  const url = fields(output.page).url
  const count = Array.isArray(output.steps) ? `${steps.length || 'no'} ${steps.length === 1 ? 'step' : 'steps'}` : 'steps'
  return say(
    call,
    // Approving a run approves every one of its actions.
    ['click and type', 'clicking and typing', `took ${count}`],
    `on ${pageName(url) ?? 'the page'}`,
    {
      problem: runProblem(output),
      nothing: steps.length === 0,
      // A refused step is tried another way: the run itself can still be done.
      note: refused > 0 ? `${refused} of ${steps.length} steps failed on the way` : undefined,
      link: pageLink(url),
    },
  )
}
