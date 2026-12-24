/**
 * Whether words have room with the largest letters of a phone: twice the usual size. No screen is told how large they
 * are, so what is here must hold for all of them.
 *
 * It lays a page out sideways as the phones do: a Row gives its children what they need, in order, and what is left to
 * those with a weight; everything else passes its own width on. A button that needs more than it gets is cut, and a word
 * that is wider than its place is broken in two.
 */
import { buttonWidth, wordsWidth } from '../src/model/letters'

export interface Node {
  type: string
  props?: Record<string, unknown>
  slots?: Record<string, Node[]>
}

/** Android's largest; a computer has no such setting. */
let letters = 2
const wide = (words: string, size: number) => wordsWidth(words, size) * letters

/** Each role's letters, and how high its lines are. */
const ROLES: Record<string, [size: number, line: number]> = {
  display: [28, 34],
  title: [18, 24],
  large: [16, 24],
  heading: [16, 22],
  small: [12, 16],
  smallStrong: [12, 16],
  micro: [11, 14],
  code: [12, 16],
  codeSmall: [11, 14],
}
const isCode = (node: Node) => ['code', 'codeSmall'].includes(String(node.props?.role))
const textWidth = (words: string, node: Node) =>
  isCode(node) ? words.length * 0.6 * sizeOf(node) * letters : wide(words, sizeOf(node))
const roleOf = (node: Node) => ROLES[String(node.props?.role)] ?? [14, 20]
const sizeOf = (node: Node) => Number(node.props?.size ?? roleOf(node)[0])
const lineOf = (node: Node) => sizeOf(node) * (roleOf(node)[1] / roleOf(node)[0])
const OWN: Record<string, number> = {
  IconButton: 36,
  Avatar: 32,
  Icon: 16,
  Spinner: 16,
  StatusDot: 8,
  Pin: 24,
  Divider: 1,
  Image: 0,
  Spacer: 0,
}

const kids = (node: Node): Node[] =>
  Object.values(node.slots ?? {})
    .flat()
    .filter((n) => n.props?.visible !== false)
/** Its padding on both sides together. */
const sides = (node: Node): number => {
  const p = node.props?.padding
  if (!Array.isArray(p)) return Number(p ?? 0) * 2
  return p.length === 2 ? p[1] * 2 : p[1] + p[3]
}
/** The same above and below. */
const ends = (node: Node): number => {
  const p = node.props?.padding
  return Array.isArray(p) ? (p.length === 2 ? p[0] * 2 : p[0] + p[2]) : Number(p ?? 0) * 2
}
const gaps = (node: Node, n: number) => Number(node.props?.gap ?? 0) * Math.max(0, n - 1)
const weight = (node: Node) => Number(node.props?.weight ?? 0)
const wordsOf = (node: Node) => String(node.props?.text ?? '')
const most = (all: number[]) => Math.max(0, ...all)

const shownKeys = (keys: string) =>
  keys
    .replace('mod', 'ctrl')
    .split('+')
    .map((key) => key[0].toUpperCase() + key.slice(1))
    .join('+')

/** It scrolls downwards, and has neither a height nor a weight. */
const isLoose = (node: Node): boolean =>
  node.type === 'Scroll' && node.props?.axis !== 'horizontal' && !weight(node) && !(Number(node.props?.height) > 0)
/** On an iPhone what is loose takes all the height there is. On Android, `hugs`, what one writes with is made of such. */
export function endless(node: Node, hugs = false): string[] {
  if (hugs && node.props?.testTag === 'over') return []
  if (isLoose(node)) return [`a Scroll with no end: ${node.props?.testTag ?? kids(node)[0]?.type}`]
  return node.type === 'Scroll' && node.props?.axis !== 'horizontal'
    ? []
    : kids(node).flatMap((one) => endless(one, hugs))
}

/** How wide it is when nothing holds it back. */
function needs(node: Node): number {
  const props = node.props ?? {}
  if (Number(props.width) > 0) return Number(props.width)
  if (props.width === -1) return Number.POSITIVE_INFINITY
  if (node.type === 'Button') {
    const icons = [props.icon ?? (props.loading ? 'spinner' : null), props.trailingIcon].filter(Boolean).length
    // The desktop, whose letters never grow, draws its key too: "Ctrl+Enter" is the widest.
    const keys = props.keys && letters === 1 ? 18 + wordsWidth(shownKeys(String(props.keys)), 11) : 0
    return buttonWidth(wordsOf(node), letters, { small: !!props.small }) + icons * 24 + keys
  }
  if (node.type === 'Text') return textWidth(wordsOf(node), node) + sides(node)
  if (node.type in OWN) return Number(props.size ?? OWN[node.type]) + sides(node)
  if (node.type === 'Badge') return wide(wordsOf(node), 11) + 16 + sides(node)
  if (node.type === 'Segmented') {
    const options = props.options as string[]
    return options.length * (most(options.map((one) => wide(one, 14))) + 28) + 6
  }
  if (node.type === 'Row') return kids(node).reduce((w, n) => w + needs(n), gaps(node, kids(node).length)) + sides(node)
  if (['Column', 'Box', 'Card'].includes(node.type)) return most(kids(node).map(needs)) + sides(node)
  throw new Error(`letters.ts can’t say how wide a ${node.type} is beside a button`)
}

/** The lines words take, each as full as whole words let it be. */
function linesOf(node: Node, room: number): number {
  let lines = 0
  for (const part of wordsOf(node).split('\n')) {
    let x = Number.POSITIVE_INFINITY
    for (const word of part.split(' ')) {
      const w = textWidth(word, node)
      const next = x + textWidth(' ', node) + w
      if (next <= room) x = next
      else {
        lines += Math.max(1, Math.ceil(w / Math.max(1, room)))
        x = w % Math.max(1, room)
      }
    }
  }
  return lines
}

/** The app's own bar over a page: as tall as its two lines, once these are. */
const barTall = () => Math.max(56, 33.5 * letters)

/** How tall it is in the `room` it has, when nothing holds it back. */
function tall(node: Node, most: number): number {
  const props = node.props ?? {}
  // Of its own width it is no wider than that, and its words have more lines.
  const room = Number(props.width) > 0 ? Math.min(most, Number(props.width)) : most
  if (Number(props.height) > 0) return Number(props.height)
  if (node.type === 'Button') return props.small ? 32 : 44
  if (node.type === 'Chip') return 32
  if (node.type === 'Text') {
    const lines = linesOf(node, room - sides(node))
    return Math.min(lines, Number(props.maxLines ?? lines)) * lineOf(node) * letters + ends(node)
  }
  if (node.type in OWN) return Number(props.size ?? OWN[node.type])
  if (node.type === 'TextField') {
    // It grows with its words, unless it is of one line.
    const least = Number(props.lines ?? 1)
    const said = { ...node, props: { text: props.value ?? '' } }
    const lines = least > 1 ? Math.max(least, linesOf(said, room - sides(node) - 24)) : 1
    return Math.max(44, lines * 20 * letters + 24)
  }
  const all = kids(node)
  const rooms = roomsIn(node, room)
  const each = all.map((n) => tall(n, rooms.get(n) ?? room))
  // In a Box one is over the other.
  if ((node.type === 'Row' && !props.wrap) || node.type === 'Box' || props.axis === 'horizontal')
    return Math.max(0, ...each) + ends(node)
  if (node.type === 'Row') {
    // What has no room beside the one before it goes under it.
    const gap = Number(props.gap ?? 0)
    let [h, line, x] = [0, 0, 0]
    all.forEach((n, i) => {
      const w = needs(n)
      if (x && x + gap + w > room - sides(node)) {
        h += line + gap
        line = 0
        x = 0
      }
      x += (x ? gap : 0) + w
      line = Math.max(line, each[i])
    })
    return h + line + ends(node)
  }
  return each.reduce((h, one) => h + one, gaps(node, all.length)) + ends(node)
}

/** How wide what is in it may be: a Row's children share its width, those of all others have it whole. */
function roomsIn(node: Node, room: number): Map<Node, number> {
  const all = kids(node)
  const inner = room - sides(node)
  if (node.type !== 'Row' || node.props?.wrap) return new Map(all.map((n) => [n, inner]))
  const shares = all.reduce((sum, n) => sum + weight(n), 0)
  let left = inner - gaps(node, all.length)
  const rooms = new Map<Node, number>()
  for (const one of all.filter((n) => !weight(n))) {
    rooms.set(one, Math.max(0, left))
    left -= Math.min(needs(one), Math.max(0, left))
  }
  for (const one of all.filter(weight)) rooms.set(one, (Math.max(0, left) * weight(one)) / shares)
  return rooms
}

/** The same downwards: a Column that has a height gives it to its children in order, and the rest to those with a weight. */
function heightsIn(node: Node, rooms: Map<Node, number>, height: number): Map<Node, number> {
  const all = kids(node)
  if (!['Column', 'Widget', 'Page'].includes(node.type)) return new Map(all.map((n) => [n, height]))
  const shares = all.reduce((sum, n) => sum + weight(n), 0)
  const bar = node.type === 'Page' && node.props?.topBar !== false ? barTall() : 0
  let left = height - bar - ends(node) - gaps(node, all.length)
  const heights = new Map<Node, number>()
  for (const one of all.filter((n) => !weight(n))) {
    heights.set(one, Math.max(0, left))
    left -= Math.min(tall(one, rooms.get(one) ?? 0), Math.max(0, left))
  }
  for (const one of all.filter(weight)) heights.set(one, (Math.max(0, left) * weight(one)) / shares)
  return heights
}

/**
 * The buttons in `node` that don't have the width of their words, or their own height, in the place it has; the words
 * that are broken in two; and the lines that are seen in half. The letters are `times` as large as usual.
 */
export function cut(node: Node, room: number, height = Number.POSITIVE_INFINITY, times = 2): string[] {
  letters = times
  return cutIn(node, room, height)
}

function cutIn(node: Node, room: number, height: number): string[] {
  const props = node.props ?? {}
  if (node.type === 'Text') {
    const has = (Number(props.width) > 0 ? Math.min(room, Number(props.width)) : room) - sides(node)
    // On one line it ends in "…".
    const long = props.maxLines === 1 ? [] : wordsOf(node).split(/[\s-]/)
    const broken = long.find((word) => textWidth(word, node) > has)
    return [
      ...(broken
        ? [`${wordsOf(node)}: ${broken} is ${Math.ceil(textWidth(broken, node))} wide in ${Math.floor(has)}`]
        : []),
      // Of more lines the phones leave out the last ones.
      // And one that has no room at all isn't there.
      ...(height > 2 && lineOf(node) * letters > height
        ? [`${wordsOf(node)}: ${Math.floor(height)} is left for a line`]
        : []),
    ]
  }
  if (node.type === 'Button') {
    const name = `#${props.testTag ?? ''} ${wordsOf(node)}`
    const need = needs({ ...node, props: { ...props, width: undefined } })
    const has = Number(props.width) > 0 ? Math.min(room, Number(props.width)) : room
    return [
      ...(need > has ? [`${name}: ${Math.ceil(need)} wide in ${Math.floor(has)}`] : []),
      ...(tall(node, room) > height ? [`${name}: ${Math.floor(height)} is left of the height`] : []),
    ]
  }
  const all = kids(node)
  const own = Number(props.width) > 0 ? Math.min(room, Number(props.width)) : room
  const high = Number(props.height) > 0 ? Number(props.height) : height
  // The bar of a surface scrolls sideways when it is wider than the surface.
  const aside = node.type === 'Canvas' || (node.type === 'Scroll' && props.axis === 'horizontal')
  const NONE = Number.POSITIVE_INFINITY
  if (aside) return all.flatMap((n) => cutIn(n, NONE, NONE))
  if (node.type === 'Scroll') return all.flatMap((n) => cutIn(n, own - sides(node), NONE))
  if (node.type === 'StatusPanel' || node.type === 'EmptyState')
    return all.flatMap((n) => cutIn(n, own - sides(node) - 32, NONE))
  // Beside its title.
  const title = node.type === 'Page' ? (node.slots?.actions ?? []) : []
  const rooms = roomsIn(node, own)
  const heights = heightsIn(node, rooms, high)
  return all.flatMap((n) => cutIn(n, (rooms.get(n) ?? 0) - (title.includes(n) ? 160 : 0), heights.get(n) ?? NONE))
}

/**
 * How wide and how tall each named thing under a page's title is when the page is `height` tall, with letters `times`
 * as large. What scrolls is not looked into: what is in it has all the height it wants.
 */
export function boxes(page: Node, room: number, height: number, times: number): Map<string, [w: number, h: number]> {
  letters = times
  const found = new Map<string, [number, number]>()
  const walk = (node: Node, room: number, height: number): void => {
    const rooms = roomsIn(node, room)
    const bar = node.type === 'Page' ? new Set([...(node.slots?.actions ?? []), ...(node.slots?.overlay ?? [])]) : null
    const isEndless = node.type === 'Scroll' && node.props?.axis !== 'horizontal'
    const under = bar ? { ...node, slots: { body: kids(node).filter((n) => !bar.has(n) && n.type !== 'Sheet') } } : node
    const given = heightsIn(under, rooms, height)
    for (const one of kids(under)) {
      const has = isEndless ? Number.POSITIVE_INFINITY : (given.get(one) ?? height)
      const stands = weight(one) || one.props?.height === -1 || one.type === 'Canvas'
      const h = stands ? has : Math.min(has, tall(one, rooms.get(one) ?? room))
      const w = Number(one.props?.width) > 0 ? Number(one.props?.width) : (rooms.get(one) ?? room)
      const tag = one.props?.testTag
      if (tag) found.set(String(tag), [Math.round(w), Math.round(h)])
      // What was left for a button, when that is less than it is tall.
      if (one.type === 'Button' && has < tall(one, room)) found.set(`cut ${tag}`, [Math.round(w), Math.round(has)])
      // One that scrolls sideways keeps what is in it to its own height.
      if (one.type !== 'Scroll' || isLoose(one) || one.props?.axis === 'horizontal') walk(one, w, h)
    }
  }
  walk(page, room, height)
  return found
}
/** How wide it is by itself. */
export function width(node: Node, times: number): number {
  letters = times
  return needs(node)
}
export const heights = (page: Node, room: number, height: number, times: number): Map<string, number> =>
  new Map([...boxes(page, room, height, times)].map(([tag, [, h]]) => [tag, h]))
