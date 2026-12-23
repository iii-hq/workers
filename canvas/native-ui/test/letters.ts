/**
 * Whether the words of every button have room with the largest letters of a phone: twice the usual size. No screen is
 * told how large they are, so what is here must hold for all of them.
 *
 * It lays a page out sideways as the phones do: a Row gives its children what they need, in order, and what is left to
 * those with a weight; everything else passes its own width on. A button that needs more than it gets is cut.
 */
export interface Node {
  type: string
  props?: Record<string, unknown>
  slots?: Record<string, Node[]>
}

/** Android's largest. */
export const LETTERS = 2
/** How wide the letters of a button are, in hundredths of their size: Inter, semibold, measured. */
const INTER = {
  25: ' ',
  27: 'Iijl',
  32: '!,.:·',
  37: '()|/‘’\'"t',
  40: 'rf-1',
  52: '*?Ls',
  58: 'kxz7FJacevy',
  62: 'Eo2bdhnpu3gq',
  67: '64589#PBR0&STZ×+',
  73: 'KYADXCUVHG',
  77: 'NOQ',
  92: 'wmM',
  102: 'W@%…—',
}
const EM = new Map(
  Object.entries(INTER).flatMap(([em, all]) => [...all].map((one) => [one, Number(em) / 100] as const)),
)
const wide = (words: string, size: number) => [...words].reduce((w, c) => w + (EM.get(c) ?? 1.02), 0) * size * LETTERS

const ROLES: Record<string, number> = {
  display: 28,
  title: 18,
  large: 18,
  heading: 16,
  small: 12,
  smallStrong: 12,
  micro: 11,
}
const sizeOf = (node: Node) => Number(node.props?.size ?? ROLES[String(node.props?.role)] ?? 14)
const OWN: Record<string, number> = {
  IconButton: 36,
  Avatar: 32,
  Icon: 16,
  Spinner: 16,
  StatusDot: 8,
  Pin: 24,
  Divider: 1,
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
const gaps = (node: Node, n: number) => Number(node.props?.gap ?? 0) * Math.max(0, n - 1)
const weight = (node: Node) => Number(node.props?.weight ?? 0)
const wordsOf = (node: Node) => String(node.props?.text ?? '')
const most = (all: number[]) => Math.max(0, ...all)

/** How wide it is when nothing holds it back. */
function needs(node: Node): number {
  const props = node.props ?? {}
  if (Number(props.width) > 0) return Number(props.width)
  if (props.width === -1) return Number.POSITIVE_INFINITY
  if (node.type === 'Button') {
    const icons = [props.icon ?? (props.loading ? 'spinner' : null), props.trailingIcon].filter(Boolean).length
    return wide(wordsOf(node), props.small ? 12 : 14) + (props.small ? 20 : 32) + icons * 24
  }
  if (node.type === 'Text') return wide(wordsOf(node), sizeOf(node)) + sides(node)
  if (node.type in OWN) return Number(props.size ?? OWN[node.type]) + sides(node)
  if (node.type === 'Segmented') {
    const options = props.options as string[]
    return options.length * (most(options.map((one) => wide(one, 14))) + 28) + 6
  }
  if (node.type === 'Row') return kids(node).reduce((w, n) => w + needs(n), gaps(node, kids(node).length)) + sides(node)
  if (['Column', 'Box', 'Card'].includes(node.type)) return most(kids(node).map(needs)) + sides(node)
  throw new Error(`letters.ts can’t say how wide a ${node.type} is beside a button`)
}

const hasButton = (node: Node): boolean => ['Button', 'IconButton'].includes(node.type) || kids(node).some(hasButton)

/** How tall it is in the `room` it has, when nothing holds it back. */
function tall(node: Node, room: number): number {
  const props = node.props ?? {}
  if (Number(props.height) > 0) return Number(props.height)
  if (node.type === 'Button') return props.small ? 32 : 44
  if (node.type === 'Text') {
    const lines = Math.max(1, Math.ceil(wide(wordsOf(node), sizeOf(node)) / Math.max(1, room)))
    return Math.min(lines, Number(props.maxLines ?? lines)) * sizeOf(node) * 1.25 * LETTERS
  }
  if (node.type in OWN) return Number(props.size ?? OWN[node.type])
  const all = kids(node)
  const rooms = roomsIn(node, room)
  const each = all.map((n) => tall(n, rooms.get(n) ?? room))
  return node.type === 'Row' && !props.wrap ? most(each) : each.reduce((h, one) => h + one, gaps(node, all.length))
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
  if (node.type !== 'Column' && node.type !== 'Widget') return new Map(all.map((n) => [n, height]))
  const shares = all.reduce((sum, n) => sum + weight(n), 0)
  let left = height - gaps(node, all.length)
  const heights = new Map<Node, number>()
  for (const one of all.filter((n) => !weight(n))) {
    heights.set(one, Math.max(0, left))
    left -= Math.min(tall(one, rooms.get(one) ?? 0), Math.max(0, left))
  }
  for (const one of all.filter(weight)) heights.set(one, (Math.max(0, left) * weight(one)) / shares)
  return heights
}

/**
 * The buttons in `node` that don't have the width of their words, or their own height, in the place it has; and the
 * words under an icon that are broken in two.
 */
export function cut(node: Node, room: number, height = Number.POSITIVE_INFINITY): string[] {
  const props = node.props ?? {}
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
  if (!all.some(hasButton)) return []
  const own = Number(props.width) > 0 ? Math.min(room, Number(props.width)) : room
  const high = Number(props.height) > 0 ? Number(props.height) : height
  // The bar of a surface scrolls sideways when it is wider than the surface.
  const aside = node.type === 'Canvas' || (node.type === 'Scroll' && props.axis === 'horizontal')
  if (aside) return all.flatMap((n) => cut(n, Number.POSITIVE_INFINITY))
  if (node.type === 'Scroll') return all.flatMap((n) => cut(n, own - sides(node)))
  if (node.type === 'StatusPanel' || node.type === 'EmptyState')
    return all.flatMap((n) => cut(n, own - sides(node) - 32))
  // Beside its title.
  const title = node.type === 'Page' ? (node.slots?.actions ?? []) : []
  const rooms = roomsIn(node, own)
  const heights = heightsIn(node, rooms, high)
  const under =
    all.some((n) => n.type === 'IconButton') && node.type === 'Column' ? all.filter((n) => n.type === 'Text') : []
  const broken = under.filter((n) =>
    wordsOf(n)
      .split(' ')
      .some((word) => wide(word, sizeOf(n)) > own - sides(node)),
  )
  return [
    ...broken.map((n) => `under an icon: ${wordsOf(n)}`),
    ...all.flatMap((n) => cut(n, (rooms.get(n) ?? 0) - (title.includes(n) ? 160 : 0), heights.get(n))),
  ]
}
