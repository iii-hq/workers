/**
 * The words on the row of an `ios-simulator::*` call: what was done, on which
 * simulator, in the tense of the call. Only some answers name the simulator;
 * the others say "the simulator". Never what was typed.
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

const say = ({ state }: Call, forms: ActionForms, thing: string): FunctionCallRowSummary => ({
  title: actionTitle(state, forms, thing),
})

const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
const LIST: ActionForms = ['list', 'listing', 'listed']
const OPEN: ActionForms = ['open', 'opening', 'opened']
const PRESS: ActionForms = ['press', 'pressing', 'pressed']
const START: ActionForms = ['start', 'starting', 'started']

/** A sentence about one simulator, which opens it on the Simulators page. */
function aboutDevice(call: Call, forms: ActionForms, sentence: (name: string) => string): Words {
  const { input, output, state } = call
  const device = fields(output.device)
  // A screenshot gives the name alone; its simulator is the one asked for.
  const name = state === 'done' ? (text(device.name) ?? text(output.device)) : undefined
  const words = say(call, forms, sentence(name ?? 'a simulator'))
  const udid = text(device.udid) ?? text(input.udid)
  if (!name || !udid) return words
  // The page keeps its last tenant unless it is told one.
  const tenant = text(output.tenant) ?? text(input.tenant) ?? 'default'
  return { ...words, link: { text: name, to: { page: 'ios-simulator', context: { tenant, udid } } } }
}

const GESTURES: Record<string, ActionForms> = {
  tap: ['tap', 'tapping', 'tapped'],
  double_tap: ['double-tap', 'double-tapping', 'double-tapped'],
  long_press: ['touch and hold', 'touching and holding', 'touched and held'],
  swipe: ['swipe', 'swiping', 'swiped'],
  pinch: ['pinch', 'pinching', 'pinched'],
}
const BUTTONS: Record<string, string> = {
  home: 'the home button',
  lock: 'the side button',
  action: 'the action button',
  volume_up: 'the volume up button',
  volume_down: 'the volume down button',
}
const KEY =
  /^(enter|return|esc|escape|tab|space|backspace|delete|(arrow)?(up|down|left|right)|home|end|page(up|down)|cmd|command|meta|ctrl|control|alt|option|shift)$/i

/** The keys by name, or `a key` when they type characters: those can be a
    password. */
function keyNames(value: unknown): string {
  const keys = list(value).filter((key): key is string => typeof key === 'string')
  const shortcut = keys.some((key) => /^(cmd|command|meta|ctrl|control)$/i.test(key))
  const told = (key: string) => KEY.test(key) || (shortcut && [...key].length === 1)
  return keys.length > 0 && keys.length <= 8 && keys.every(told) ? keys.join('+') : 'a key'
}

/** A name anybody can look up. */
function isPublicHost(hostname: string): boolean {
  const name = hostname.toLowerCase().replace(/\.$/, '')
  return name.includes('.') && !/^[\d.]+$/.test(name) && !/\.(local|internal|lan|home\.arpa|localhost)$/.test(name)
}

function openUrlWords(call: Call): Words {
  const url = text(call.input.url)
  if (!url) return null
  let words = say(call, OPEN, 'a link on the simulator')
  try {
    const { protocol, host, hostname, pathname, username, password, search } = new URL(url)
    if (/^https?:$/.test(protocol)) {
      // Host and path only: a query and a sign-in can be secrets.
      const page = `${host}${pathname === '/' ? '' : pathname}`
      words = say(call, OPEN, `${page} on the simulator`)
      // Not a link that may work once, nor a machine of a home or an office, and
      // without what follows a `#`: that can be a token too.
      if (call.state === 'done' && !username && !password && !search && isPublicHost(hostname))
        words.link = { text: page, to: { url: url.replace(/#.*$/s, '') } }
    } else words = say(call, OPEN, `a link for an app (${protocol.slice(0, -1)}) on the simulator`)
  } catch {
    // Still being written, or never one.
  }
  // The reason of the simulator repeats the address, query and all.
  return call.state === 'failed' ? { ...words, subtitle: 'The simulator could not open it' } : words
}

function listed(call: Call, found: unknown, one: string): Words {
  if (call.state !== 'done' || !Array.isArray(found)) return say(call, LIST, `${one}s`)
  if (found.length === 0) return { title: `Found no ${one}s` }
  return say(call, LIST, `${found.length} ${found.length === 1 ? one : `${one}s`}`)
}

/** A saved file without the id of its simulator before the slash. */
const mediaName = (name: unknown) => text(name)?.split('/').at(-1) || undefined

/** The parser's own words quote the value, which can be what was typed. */
export function simulatorRowSummary(message: FunctionCallMessage): Words {
  const words = wordsFor(message)
  if (!words || words.subtitle || callState(message) !== 'failed') return words
  const { error } = fields(message.output)
  const reason = text(fields(error).message) ?? text(error) ?? ''
  return /\b(invalid (type|value|length)|unknown (variant|field))\b/.test(reason)
    ? { ...words, subtitle: 'The call had a value of the wrong kind' }
    : words
}

function wordsFor(message: FunctionCallMessage): Words {
  const call: Call = {
    state: callState(message),
    input: fields(message.input),
    // A screenshot is an envelope itself, so the harness's makes it two.
    output: fields(unwrapEnvelope(unwrapEnvelope(message.output))),
  }
  const { input, output, state } = call
  switch (message.functionId) {
    case 'ios-simulator::runtimes':
      return say(call, LIST, 'the iOS versions for simulators')
    case 'ios-simulator::devices::list':
      return listed(call, output.devices, 'simulator')
    case 'ios-simulator::devices::create': {
      const name = text(input.name)
      return name ? aboutDevice(call, ['create', 'creating', 'created'], (made) => `the simulator ${state === 'done' ? made : name}`) : null
    }
    case 'ios-simulator::devices::delete':
      return say(call, DELETE, 'a simulator with its screenshots and recordings')
    case 'ios-simulator::devices::boot':
      return aboutDevice(call, START, (name) => name)
    case 'ios-simulator::devices::shutdown':
      return aboutDevice(call, ['shut down', 'shutting down', 'shut down'], (name) => name)
    case 'ios-simulator::devices::erase':
      return aboutDevice(call, ['erase', 'erasing', 'erased'], (name) => `all apps and data on ${name}`)
    case 'ios-simulator::open':
      return aboutDevice(call, OPEN, (name) => name)
    case 'ios-simulator::screenshot':
      return aboutDevice(call, ['take', 'taking', 'took'], (name) => `a screenshot of ${name}`)
    case 'ios-simulator::recording::start':
      return say(call, START, 'recording the simulator')
    case 'ios-simulator::recording::stop':
      return state === 'done' && output.ok === false
        ? { title: 'Found no recording to stop', subtitle: 'None was running' }
        : say(call, ['stop', 'stopping', 'stopped'], 'recording the simulator')
    case 'ios-simulator::media::list':
      return say(call, LIST, 'screenshots and recordings')
    case 'ios-simulator::media::read': {
      const name = mediaName(input.name)
      return name ? say(call, ['read', 'reading', 'read'], name) : null
    }
    case 'ios-simulator::media::delete': {
      const name = mediaName(input.name)
      if (!name) return null
      return state === 'done' && output.removed === false
        ? { title: `Found no ${name} to delete` }
        : say(call, DELETE, name)
    }
    case 'ios-simulator::gesture': {
      const kind = text(input.kind)
      const forms = kind && Object.hasOwn(GESTURES, kind) ? GESTURES[kind] : undefined
      return forms ? say(call, forms, 'on the simulator') : null
    }
    case 'ios-simulator::button': {
      const name = text(input.button)
      const button = name && Object.hasOwn(BUTTONS, name) ? BUTTONS[name] : undefined
      if (!button) return null
      const forms: ActionForms = input.phase === 'up' ? ['let go of', 'letting go of', 'let go of'] : PRESS
      return say(call, forms, `${button} of the simulator`)
    }
    case 'ios-simulator::type':
      return say(call, ['type', 'typing', 'typed'], 'on the simulator')
    case 'ios-simulator::key': {
      const words = say(call, PRESS, `${keyNames(input.keys)} on the simulator`)
      // The worker's reason repeats a key it does not know.
      const { error } = fields(message.output)
      const reason = text(fields(error).message) ?? text(error)
      return state === 'failed' && reason?.includes('unknown key')
        ? { ...words, subtitle: 'The simulator has no such key' }
        : words
    }
    case 'ios-simulator::apps::launch':
    case 'ios-simulator::apps::terminate': {
      const app = text(input.bundle_id)
      const forms: ActionForms = message.functionId.endsWith('launch') ? OPEN : ['close', 'closing', 'closed']
      return app ? say(call, forms, `the app ${app} on the simulator`) : null
    }
    case 'ios-simulator::open-url':
      return openUrlWords(call)
    default:
      return null
  }
}
