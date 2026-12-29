/**
 * Where a page's things stand, worked out as an iPad does (`NodeStack`, `FlowLayout` and `CardTopBar` of the app): in
 * a row each child without a weight is offered what the ones before it left, words take no more than that, a row that
 * wraps takes all of it, a button takes what it needs and is off the screen where that isn't there, and the weights
 * share what is left at last. A bar's things stand at its right, and its title has what they leave.
 */
import type { Drawn } from './laid'

export interface Stood {
  node: Drawn
  from: number
  to: number
  /** What it takes to be whole. */
  needs: number
}
/** Never drawn where they are written. */
const OVER = new Set(['Sheet', 'Dialog', 'Menu'])
/** A letter of each role, a little wider than it is. */
const LETTERS: Record<string, number> = { small: 6.5, micro: 6.5, codeSmall: 7, title: 9.6, display: 16 }
const TIMES: Record<string, number> = { time: 8, short: 16, dateTime: 16 }
/** What is never narrower than it needs: it goes off the screen instead. */
const STIFF = new Set(['Button', 'IconButton', 'Icon', 'StatusDot', 'Segmented', 'Spacer'])
const BACK = 40
const EDGE = 8
/** The list beside what is chosen in it. */
const LIST = 360

const num = (n: Drawn, name: string): number => (typeof n.props?.[name] === 'number' ? (n.props[name] as number) : 0)
const inside = (n: Drawn, slot?: string): Drawn[] =>
  (slot ? (n.slots?.[slot] ?? []) : Object.values(n.slots ?? {}).flat()).filter(
    (c) => c.props?.visible !== false && !OVER.has(c.type),
  )
const pads = (n: Drawn): [number, number] => {
  const p = n.props?.padding
  if (!Array.isArray(p)) return [Number(p ?? 0), Number(p ?? 0)]
  const [, right, , left] = p.length === 2 ? [p[0], p[1], p[0], p[1]] : p
  return [Number(left), Number(right)]
}
const gaps = (n: Drawn, of: Drawn[]) => num(n, 'gap') * Math.max(0, of.length - 1)
const sum = (of: number[]) => of.reduce((a, b) => a + b, 0)

/** How wide it is by itself, with letters `text` times as large. */
export function needs(n: Drawn, text: number): number {
  const [p, own] = [n.props ?? {}, num(n, 'width')]
  if (own > 0) return own
  const letters = (s: unknown, each: number) => String(s ?? '').length * each * text
  if (n.type === 'Text') return letters(p.text, LETTERS[String(p.role)] ?? 7.4)
  if (n.type === 'Timestamp') return (TIMES[String(p.style)] ?? 16) * (LETTERS[String(p.role)] ?? 7.4) * text
  if (n.type === 'Icon') return num(n, 'size') || 16
  if (n.type === 'IconButton') return num(n, 'size') || 36
  if (n.type === 'StatusDot') return 8
  if (n.type === 'Spacer') return num(n, 'size')
  if (n.type === 'Button')
    return (
      letters(p.text, p.small ? 6.5 : 7.4) +
      (p.small ? 20 : 32) +
      (p.icon ? (p.small ? 22 : 24) : 0) +
      (p.trailingIcon ? 22 : 0)
    )
  if (n.type === 'Segmented') return sum((p.options as string[]).map((o) => letters(o, 6.5) + 20))
  const [of, [l, r]] = [inside(n), pads(n)]
  const all = of.map((k) => needs(k, text))
  return (n.type === 'Row' ? sum(all) + gaps(n, of) : Math.max(0, ...all)) + l + r
}

/** All that is on a page as wide as `width`, its bar's title too (`type: 'title'`). */
export function stands(page: Drawn, width: number, text: number, wide: boolean): Stood[] {
  const out: Stood[] = []
  /** Puts it at `from`, offers it `offer`, and says how wide it became. */
  const put = (n: Drawn, from: number, offer: number, fills = false): number => {
    const me: Stood = { node: n, from, to: from, needs: needs(n, text) }
    out.push(me)
    const own = num(n, 'width')
    const has = own > 0 ? own : offer
    const [of, [l, r]] = [inside(n), pads(n)]
    const inner = Math.max(0, has - l - r)
    let took = 0
    if (n.type === 'ListDetail' && wide) {
      for (const c of inside(n, 'list')) put(c, from, LIST, true)
      for (const c of inside(n, 'detail')) put(c, from + LIST + 1, has - LIST - 1, true)
      took = has
    } else if (n.type === 'Row' && n.props?.wrap) {
      let x = 0
      for (const c of of) {
        const w = Math.min(needs(c, text), inner)
        if (x && x + w > inner) x = 0
        put(c, from + l + x, w)
        x += w + num(n, 'gap')
      }
      took = has
    } else if (n.type === 'Row') took = row(of, from + l, inner, num(n, 'gap')) + l + r
    else if (STIFF.has(n.type)) took = me.needs
    else if (!of.length) took = Math.min(me.needs, has)
    else took = Math.max(...of.map((c) => put(c, from + l, inner, c.props?.width === -1))) + l + r
    const w = own > 0 ? own : fills || own === -1 ? offer : took
    me.to = from + w
    return w
  }
  const measure = (n: Drawn, offer: number): number => {
    const [had, w] = [out.length, put(n, 0, offer)]
    out.length = had
    return w
  }
  /** Side by side from `from` on; says how long they are together. */
  const row = (of: Drawn[], from: number, offer: number, gap: number): number => {
    let left = offer - gap * Math.max(0, of.length - 1)
    const parts = of.map((c): [offered: number, wide: number] => {
      if (num(c, 'weight')) return [0, 0]
      const offered = Math.max(0, left)
      const w = measure(c, offered)
      left -= w
      return [offered, w]
    })
    const all = sum(of.map((c) => num(c, 'weight')))
    let x = from
    of.forEach((c, i) => {
      const weight = num(c, 'weight')
      const share = weight ? (Math.max(0, left) * weight) / all : 0
      put(c, x, weight ? share : parts[i][0], weight > 0)
      x += (weight ? share : parts[i][1]) + gap
    })
    return Math.max(0, x - from - gap)
  }
  const bar = inside(page, 'actions')
  // A sign alone has its place whatever stands before it.
  const signs = sum(bar.map((c) => (c.type === 'IconButton' ? needs(c, text) + 4 : 0)))
  const others = bar.filter((c) => c.type !== 'IconButton')
  const took = sum(others.map((c) => measure(c, width - BACK - EDGE - signs) + 4))
  const at = Math.max(BACK, width - EDGE - signs - took)
  out.push({ node: { type: 'title', props: page.props }, from: BACK, to: at, needs: 0 })
  row(bar, at, width - EDGE - at, 4)
  for (const slot of ['top', 'body', 'bottom']) for (const c of inside(page, slot)) put(c, 0, width, true)
  return out
}
