/** Everything the app says of a computer and of what was done on it. */
import type { Act, Machine, Session } from './api'

export const SECOND = 1000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

/** The size of the screen the places of an act are in. */
export function sizeOf(act: Act, machine?: Machine): { w: number; h: number } | null {
  const shown = act.after ?? act.before
  const [w, h] = [shown?.width || machine?.width || 0, shown?.height || machine?.height || 0]
  return w > 0 && h > 0 ? { w, h } : null
}

/** Where on the picture, 0..1; null when it isn't known. */
export function spotOf(act: Act, machine?: Machine): { x: number; y: number } | null {
  const size = sizeOf(act, machine)
  if (!size || act.x === null || act.y === null) return null
  const inside = (v: number) => Math.min(1, Math.max(0, v))
  return { x: inside(act.x / size.w), y: inside(act.y / size.h) }
}

const THIRDS = [
  ['at the top left', 'at the top', 'at the top right'],
  ['on the left', 'in the middle', 'on the right'],
  ['at the bottom left', 'at the bottom', 'at the bottom right'],
]
/** A place in words: which ninth of the screen. */
export function place(spot: { x: number; y: number }): string {
  const third = (v: number) => (v < 1 / 3 ? 0 : v > 2 / 3 ? 2 : 1)
  return THIRDS[third(spot.y)][third(spot.x)]
}

const ROLES = new Map([
  ['push_button', 'button'],
  ['text_field', 'field'],
  ['text_area', 'field'],
  ['combo_box', 'list'],
  ['check_box', 'box'],
])
const roleText = (role: string) => ROLES.get(role) ?? role.replace(/_/g, ' ').toLowerCase()
const an = (word: string) => `${/^[aeiou]/i.test(word) ? 'an' : 'a'} ${word}`
/** The thing it was done to: “Count”, or a field. */
const thing = (act: Act) =>
  act.target ? (act.target.name ? `“${act.target.name}”` : an(roleText(act.target.role))) : ''

export const many = (n: number, one: string, more = `${one}s`): string =>
  `${n.toLocaleString('en-US')} ${n === 1 ? one : more}`

/** `12 actions`, or `200+ actions` where there may be older ones that were not read. */
export const actions = (n: number, cut: boolean): string => (cut ? `${n}+ actions` : many(n, 'action'))

const KEYS = new Map([
  ['ctrl', 'Ctrl'],
  ['control', 'Ctrl'],
  ['cmd', 'Cmd'],
  ['command', 'Cmd'],
  ['meta', 'Cmd'],
  ['super', 'Super'],
  ['alt', 'Alt'],
  ['option', 'Option'],
  ['shift', 'Shift'],
])
const keyText = (key: string) =>
  KEYS.get(key.toLowerCase()) ?? (key.length === 1 ? key.toUpperCase() : key[0].toUpperCase() + key.slice(1))
export const keysText = (keys: readonly string[]) => keys.map(keyText).join(' ')

const VERBS: Record<string, string> = {
  click: 'Clicked',
  right_click: 'Right-clicked',
  double_click: 'Double-clicked',
  move: 'Pointed',
  drag: 'Dragged',
  scroll: 'Scrolled',
  type: 'Typed',
  press: 'Pressed',
  invoke: 'Pressed',
  set_value: 'Typed',
  toggle: 'Switched',
  select: 'Chose',
}
export const verb = (act: Act): string => (act.characters !== null ? 'Typed' : (VERBS[act.action] ?? 'Did something'))

/** Clicks, and what else is done at one place. */
export const isPointed = (act: Act): boolean => ['click', 'right_click', 'double_click'].includes(act.action)
export const isTyped = (act: Act): boolean => act.characters !== null || act.action === 'set_value'

function scrolled(act: Act): string {
  if (Math.abs(act.scrollX) > Math.abs(act.scrollY)) return act.scrollX > 0 ? 'Scrolled right' : 'Scrolled left'
  return act.scrollY < 0 ? 'Scrolled up' : 'Scrolled down'
}

/** What was done, as a title: `Clicked at the bottom right`, `Typed into “Count”`. */
export function actTitle(act: Act, machine?: Machine): string {
  const at = spotOf(act, machine)
  const where = at ? ` ${place(at)}` : ''
  switch (act.action) {
    case 'scroll':
      return scrolled(act)
    case 'drag':
      return at ? `Dragged from ${place(at).replace(/^(at|on|in) /, '')}` : 'Dragged'
    case 'set_value':
      return act.target ? `Typed into ${thing(act)}` : `Typed ${many(act.characters ?? 0, 'character')}`
    case 'invoke':
    case 'toggle':
    case 'select':
      return act.target ? `${verb(act)} ${thing(act)}` : verb(act)
  }
  if (act.characters !== null) return `Typed ${many(act.characters, 'character')}`
  if (act.keys.length) return `Pressed ${keysText(act.keys)}`
  return `${verb(act)}${where}`
}

/** What it did to the screen. */
export function outcome(act: Act): string {
  if (!act.ok) return 'The computer refused it'
  if (!act.settled) return 'Looking at the screen'
  if (act.changed === false) return 'Nothing changed'
  if (act.changed) return 'The screen changed'
  if (act.unsure === 'next_act') return 'The next one came too soon to tell'
  if (act.unsure === 'moving') return 'Too much moves by itself to tell'
  return 'No picture to compare'
}

/** Under a title that names several computers: the text of what was typed is nobody's to read. */
export const outcomeOn = (act: Act, computer: string): string =>
  `${computer}. ${isTyped(act) && act.ok && act.changed !== false ? 'The text isn’t shown' : outcome(act)}`

export const wentNowhere = (act: Act): boolean => act.settled && act.changed === false

const ORDINALS = ['', '', '2nd', '3rd']
export const ordinal = (n: number): string => ORDINALS[n] ?? `${n}th`

/** How long: `8 s`, `3 min`, `2 h`, `4 days`. */
export function span(ms: number): string {
  if (ms < MINUTE) return `${Math.max(0, Math.floor(ms / SECOND))} s`
  if (ms < HOUR) return `${Math.floor(ms / MINUTE)} min`
  if (ms < 2 * DAY) return `${Math.floor(ms / HOUR)} h`
  return `${Math.floor(ms / DAY)} days`
}
export const ago = (at: number, now: number): string => (now - at < SECOND ? 'now' : `${span(now - at)} ago`)

/** A running time: 0:42, 1:02:33. */
export function running(ms: number): string {
  const s = Math.max(0, Math.floor(ms / SECOND))
  const two = (n: number) => String(n).padStart(2, '0')
  const [h, m] = [Math.floor(s / 3600), Math.floor(s / 60) % 60]
  return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`
}

const SYSTEMS = new Map([
  ['macos', 'macOS'],
  ['windows', 'Windows'],
  ['linux', 'Linux'],
])
export const osText = (os: string): string => SYSTEMS.get(os.toLowerCase()) ?? os

export const isSandbox = (m: Machine): boolean => m.endpoint.startsWith('sandbox:')
export const isNative = (m: Machine): boolean => m.endpoint === 'native'
/** What goes to this address can be read on the way: it has no encryption, and leaves the engine's computer. */
export function readable(endpoint: string): boolean {
  const [, scheme, host] = /^(?:([a-z]+):\/\/)?(?:[^@/]*@)?(\[[^\]]*\]|[^:/]*)/i.exec(endpoint.trim()) ?? []
  if (!host || endpoint === 'native' || /^sandbox$/i.test(host) || /^(wss|https)$/i.test(scheme ?? '')) return false
  return !/^(localhost|127(\.\d+){1,3}|\[::1\]|0\.0\.0\.0)$/i.test(host)
}
/** The computer the engine runs on, before it is open. */
export const nativeName = (os: string): string =>
  os === 'macos' ? 'This Mac' : os === 'windows' ? 'This PC' : 'This computer'

function givenName(m: Machine): string {
  if (m.name) return m.name
  if (isSandbox(m)) return 'Sandbox'
  if (isNative(m)) return nativeName(m.os)
  const host = /^(?:[a-z]+:\/\/)?(?:[^@/]*@)?([^:/]+)/i.exec(m.endpoint)?.[1]
  if (!host) return 'Another computer'
  // An address stays whole; a name loses its domain.
  return /^[\d.]+$/.test(host) ? host : host.split('.')[0]
}

/** A name for each computer: the second Sandbox is Sandbox 2. */
export function namesOf(machines: readonly Machine[]): Map<string, string> {
  const names = new Map<string, string>()
  const used = new Map<string, number>()
  for (const m of [...machines].sort((a, b) => a.openedAt - b.openedAt)) {
    const name = givenName(m)
    const nth = (used.get(name) ?? 0) + 1
    used.set(name, nth)
    names.set(m.computer, nth > 1 ? `${name} ${nth}` : name)
  }
  return names
}

/** `Linux, 1280 × 800`. */
export const factsOf = (m: Machine): string =>
  [osText(m.os), m.width && m.height ? `${m.width} × ${m.height}` : ''].filter(Boolean).join(', ')

export const asks = (s: Session): boolean => s.run?.stage === 'asking'
export const works = (s: Session): boolean => s.run?.stage === 'running'
