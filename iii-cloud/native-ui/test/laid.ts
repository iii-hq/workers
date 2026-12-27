/**
 * Where things stand in a row, worked out as a host does: what has no weight is as wide as what is in it, and the
 * weights share what that leaves. Only what is laid over a chart is known here: rows, columns, boxes, words, pictures.
 */
import type { Json } from './world'

export interface Drawn {
  type: string
  props?: Json
  slots?: Record<string, Drawn[]>
}
export interface Put {
  node: Drawn
  from: number
  to: number
}
/** A letter of the code face, as the smallest role has it. */
export const LETTER = 6.6

export const kids = (n: Drawn): Drawn[] => Object.values(n.slots ?? {}).flat()
const num = (n: Drawn, name: string): number => (typeof n.props?.[name] === 'number' ? (n.props[name] as number) : 0)
/** At the left and at the right, as left to right has them. */
const pads = (n: Drawn): [number, number] => {
  const p = n.props?.padding
  if (!Array.isArray(p)) return [Number(p ?? 0), Number(p ?? 0)]
  const [, right, , left] = p.length === 2 ? [p[0], p[1], p[0], p[1]] : p
  return [Number(left), Number(right)]
}
/** How wide it is by itself; `text`: how much larger the person's text is. */
export function wideOf(n: Drawn, text = 1): number {
  const own = num(n, 'width')
  if (own > 0) return own
  const [l, r] = pads(n)
  if (n.type === 'Text')
    return (
      Math.max(
        ...String(n.props?.text ?? '')
          .split('\n')
          .map((x) => x.length),
      ) *
        LETTER *
        text +
      l +
      r
    )
  if (n.type === 'Spacer') return num(n, 'size')
  const all = kids(n).map((k) => wideOf(k, text))
  return (n.type === 'Row' ? all.reduce((a, b) => a + b, 0) : Math.max(0, ...all)) + l + r
}

/** Everything under `n`, which has `width` from `from` on. */
export function laid(n: Drawn, width: number, text = 1, from = 0): Put[] {
  const out: Put[] = [{ node: n, from, to: from + width }]
  const all = kids(n)
  if (n.type === 'Row') {
    const own = all.map((k) => (num(k, 'weight') > 0 ? 0 : num(k, 'width') === -1 ? 0 : wideOf(k, text)))
    const whole = all.reduce((a, k) => a + num(k, 'weight'), 0)
    const left = Math.max(0, width - own.reduce((a, b) => a + b, 0))
    let x = from
    all.forEach((k, i) => {
      const w = num(k, 'weight') > 0 ? (left * num(k, 'weight')) / whole : own[i]
      out.push(...laid(k, w, text, x))
      x += w
    })
    return out
  }
  for (const k of all) {
    const w = num(k, 'width') === -1 || k.type === 'Row' ? width : Math.min(width, wideOf(k, text))
    const at = n.props?.align === 'center' ? from + (width - w) / 2 : from
    out.push(...laid(k, w, text, at))
  }
  return out
}
export const middle = (p: Put): number => (p.from + p.to) / 2
