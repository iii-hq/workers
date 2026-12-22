/** What the screens say: names, actions and errors in plain words (the host formats nothing). */

import { IiiError } from '@iii-dev/native-ui'
import type { Desktop } from './api'

const two = (n: number) => (n < 10 ? `0${n}` : String(n))

/** `14:03`, local time. */
export function clock(ms: number): string {
  const d = new Date(ms)
  return Number.isNaN(d.getTime()) ? '' : `${two(d.getHours())}:${two(d.getMinutes())}`
}

/** What a person calls a desktop, by where it runs. */
export function nameOf(d: Desktop): string {
  if (d.endpoint === 'native') return d.os === 'macos' ? 'This Mac' : 'This machine'
  if (d.endpoint.startsWith('sandbox:')) return 'Sandbox'
  const host = d.endpoint.replace(/^[a-z]+:\/\//, '').split(/[/:]/)[0]
  return host || 'Desktop'
}

/** The names of all of them: two of a kind get their id, so no two read alike. */
export function namesOf(all: Desktop[]): Map<string, string> {
  const count = new Map<string, number>()
  for (const d of all) count.set(nameOf(d), (count.get(nameOf(d)) ?? 0) + 1)
  return new Map(all.map((d) => [d.id, (count.get(nameOf(d)) ?? 0) > 1 ? `${nameOf(d)} ${d.id}` : nameOf(d)]))
}

export interface Done {
  /** `Clicked on the left`. */
  title: string
  /** Where on the desktop, in its pixels, when the action has a place. */
  at: { x: number; y: number } | null
  /** Moving the pointer or scrolling at the end of a page may well change nothing. */
  expectsChange: boolean
}

/** A place on the desktop in words: nine areas. */
export function placeOf(x: number, y: number, width: number, height: number): string {
  if (width <= 0 || height <= 0) return ''
  const col = x < width / 3 ? 'left' : x > (width * 2) / 3 ? 'right' : ''
  const row = y < height / 3 ? 'top' : y > (height * 2) / 3 ? 'bottom' : ''
  if (row && col) return `at the ${row} ${col}`
  if (row) return `at the ${row}`
  if (col) return `on the ${col}`
  return 'in the middle'
}

export const typed = (n: number): string => (n === 1 ? 'Typed 1 character' : `Typed ${n} characters`)

const CLICKS: [RegExp, string][] = [
  [/^left click at \((-?\d+), (-?\d+)\)/, 'Clicked'],
  [/^right click at \((-?\d+), (-?\d+)\)/, 'Right-clicked'],
  [/^double click at \((-?\d+), (-?\d+)\)/, 'Double-clicked'],
]

/** `computer::act`'s `detail` in words. One this app does not know shows as it came. */
export function doneOf(detail: string, width: number, height: number): Done {
  for (const [re, verb] of CLICKS) {
    const m = re.exec(detail)
    if (!m) continue
    const at = { x: Number(m[1]), y: Number(m[2]) }
    return { title: `${verb} ${placeOf(at.x, at.y, width, height)}`.trim(), at, expectsChange: true }
  }
  let m = /^move to \((-?\d+), (-?\d+)\)/.exec(detail)
  if (m) return { title: 'Moved the pointer', at: { x: Number(m[1]), y: Number(m[2]) }, expectsChange: false }
  m = /^scroll \((-?\d+), (-?\d+)\)/.exec(detail)
  if (m) {
    const [sx, sy] = [Number(m[1]), Number(m[2])]
    const way = sy > 0 ? 'down' : sy < 0 ? 'up' : sx > 0 ? 'right' : 'left'
    return { title: `Scrolled ${way}`, at: null, expectsChange: false }
  }
  if (/^drag /.test(detail)) return { title: 'Dragged', at: null, expectsChange: true }
  m = /^type (\d+) chars/.exec(detail)
  if (m) return { title: typed(Number(m[1])), at: null, expectsChange: true }
  m = /^press (.+)/.exec(detail)
  if (m) return { title: `Pressed ${m[1]}`, at: null, expectsChange: false }
  m = /^dispatched (invoke|set_value|toggle|select) on \S+ \(([^"]*)(?:"(.*)")?/.exec(detail)
  if (m) {
    const verb = { invoke: 'Pressed', set_value: 'Filled in', toggle: 'Switched', select: 'Chose' }[m[1]] ?? 'Used'
    // `button "Save"`: its name when it has one, else what it is.
    const what = m[3] ? `“${m[3]}”` : `a ${(m[2].split(')')[0] ?? '').trim().replace(/_/g, ' ')}`
    return { title: `${verb} ${what}`, at: null, expectsChange: true }
  }
  return { title: detail || 'Did something', at: null, expectsChange: false }
}

/** The person-facing reason of a failed call: the worker's words, never JSON or a code. */
export function readable(err: unknown): string {
  if (err instanceof IiiError) {
    switch (err.code) {
      case 'timeout':
        return "The engine didn't answer in time"
      case 'not_connected':
      case 'connection_lost':
        return 'The engine is not connected'
      case 'function_not_found':
        return 'This engine runs an older computer worker. Update it to use this.'
    }
  }
  const message = clean(err instanceof Error ? err.message : typeof err === 'string' ? err : '')
  if (message.startsWith('CONTROL_HELD')) return 'Someone else is in control of this computer'
  return message || 'Something went wrong'
}

/** A message that is itself JSON (`{"message": …}` or `{"error": …}`) gives its text. */
function clean(message: string): string {
  const text = message.trim()
  if (text.startsWith('{')) {
    try {
      const v = JSON.parse(text) as Record<string, unknown>
      const inner = v.message ?? v.error
      if (typeof inner === 'string') return clean(inner)
    } catch {
      // Not JSON after all: the text as it is.
    }
  }
  return text.replace(/^(handler error|Error|IiiError):\s*/i, '')
}
