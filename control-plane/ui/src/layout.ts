/**
 * Where everything goes on the activity map: one region per group, the tree of
 * each group laid out left to right by depth, regions packed in shelves.
 * Deterministic: the same work lays out the same way, so a refresh never
 * shuffles the map under the person's eyes.
 */

import { flatten, type TreeNode, type WorkGroup } from './model'
import type { ActivitySummary } from './types'

export const COL = 150
export const ROW = 86
const FLAT_ROWS = 4
const PAD = 22
const HEADER = 58
const GAP = 22
const SHELF = 1080
const MIN_REGION = 230
const PORT_ROOM = 70

export interface PlacedNode {
  id: string
  x: number
  y: number
  r: number
  depth: number
  groupId: string
  activity: ActivitySummary
  ports: number[]
}

export interface PlacedRegion {
  id: string
  kind: WorkGroup['kind']
  title: string
  projectId: string | null
  x: number
  y: number
  w: number
  h: number
}

export interface PlacedEdge {
  id: string
  from: string
  to: string
  d: string
  kind: 'spawn' | 'uses' | 'depends'
}

export interface MapLayout {
  width: number
  height: number
  regions: PlacedRegion[]
  nodes: PlacedNode[]
  edges: PlacedEdge[]
  byId: Map<string, PlacedNode>
}

/** Memory is the node's size: 12 to 28, by the square root of its share of the largest. */
export function radiusOf(rss: number | null, maxRss: number): number {
  if (rss == null || maxRss <= 0) return 14
  return Math.round(12 + 16 * Math.sqrt(Math.min(1, rss / maxRss)))
}

/** The ring is CPU: the arc's share of the circle, 0 to 1. */
export function ringShare(cpu: number | null): number {
  if (cpu == null) return 0
  return Math.max(0, Math.min(1, cpu / 100))
}

function leaves(node: TreeNode): number {
  return node.children.length === 0 ? 1 : node.children.reduce((n, c) => n + leaves(c), 0)
}

function depthOf(roots: TreeNode[]): number {
  let max = 0
  for (const { depth } of flatten(roots)) max = Math.max(max, depth)
  return max
}

interface Local {
  node: TreeNode
  depth: number
  slot: number
}

/** Slots (rows, fractional) for each node: leaves take consecutive rows, a parent sits at the middle of its children. */
function slots(roots: TreeNode[]): { placed: Local[]; rows: number } {
  const placed: Local[] = []
  let next = 0
  const walk = (node: TreeNode, depth: number): number => {
    if (node.children.length === 0) {
      const slot = next
      next += 1
      placed.push({ node, depth, slot })
      return slot
    }
    const first = node.children.map((c) => walk(c, depth + 1))
    const slot = (first[0] + first[first.length - 1]) / 2
    placed.push({ node, depth, slot })
    return slot
  }
  for (const root of roots) walk(root, 0)
  return { placed, rows: Math.max(1, next) }
}

export function layoutMap(groups: WorkGroup[]): MapLayout {
  const maxRss = Math.max(0, ...groups.flatMap((g) => g.rows.map((a) => a.rss_bytes ?? 0)))
  const regions: PlacedRegion[] = []
  const nodes: PlacedNode[] = []
  const edges: PlacedEdge[] = []
  const byId = new Map<string, PlacedNode>()

  let shelfY = 0
  let shelfX = 0
  let shelfH = 0
  let width = 0

  for (const group of groups) {
    // A group of loose nodes (no parent among them) wraps into columns of four.
    const flat = group.roots.length > FLAT_ROWS && group.roots.every((r) => r.children.length === 0)
    const { placed, rows } = flat
      ? {
          placed: group.roots.map((node, i) => ({ node, depth: Math.floor(i / FLAT_ROWS), slot: i % FLAT_ROWS })),
          rows: FLAT_ROWS,
        }
      : slots(group.roots)
    const depth = flat ? Math.ceil(group.roots.length / FLAT_ROWS) - 1 : depthOf(group.roots)
    const hasPorts = group.rows.some((a) => (a.ports?.length ?? 0) > 0)
    const w = Math.max(MIN_REGION, PAD * 2 + 34 + depth * COL + 34 + (hasPorts ? PORT_ROOM : 0))
    const h = HEADER + PAD + rows * ROW
    if (shelfX > 0 && shelfX + w > SHELF) {
      shelfY += shelfH + GAP
      shelfX = 0
      shelfH = 0
    }
    const region: PlacedRegion = {
      id: group.id,
      kind: group.kind,
      title: group.title,
      projectId: group.projectId,
      x: shelfX,
      y: shelfY,
      w,
      h,
    }
    regions.push(region)
    for (const { node, depth: d, slot } of placed) {
      const a = node.activity
      const placedNode: PlacedNode = {
        id: a.id,
        x: region.x + PAD + 34 + d * COL,
        y: region.y + HEADER + slot * ROW + ROW / 2 - 6,
        r: radiusOf(a.rss_bytes, maxRss),
        depth: d,
        groupId: group.id,
        activity: a,
        ports: a.ports ?? [],
      }
      nodes.push(placedNode)
      byId.set(a.id, placedNode)
    }
    shelfX += w + GAP
    shelfH = Math.max(shelfH, h)
    width = Math.max(width, region.x + w)
  }

  for (const node of nodes) {
    const parent = node.activity.parent_id ? byId.get(node.activity.parent_id) : undefined
    if (parent && parent.groupId === node.groupId) {
      edges.push({
        id: `spawn:${parent.id}>${node.id}`,
        from: parent.id,
        to: node.id,
        kind: 'spawn',
        d: curve(parent, node),
      })
    }
  }

  return { width: Math.max(width, MIN_REGION), height: shelfY + shelfH, regions, nodes, edges, byId }
}

function curve(a: PlacedNode, b: PlacedNode): string {
  const x1 = a.x + a.r + 2
  const x2 = b.x - b.r - 2
  const mid = (x1 + x2) / 2
  return `M${x1},${a.y} C${mid},${a.y} ${mid},${b.y} ${x2},${b.y}`
}

/** A line between two nodes anywhere on the map, for the relations the selected node has. */
export function relationEdge(layout: MapLayout, source: string, target: string, kind: 'uses' | 'depends'): PlacedEdge | null {
  const a = layout.byId.get(source)
  const b = layout.byId.get(target)
  if (!a || !b) return null
  const sameGroup = a.groupId === b.groupId
  const dx = b.x - a.x
  const dy = b.y - a.y
  const lift = sameGroup ? 0 : Math.min(120, Math.abs(dy) / 3 + 30)
  const c1x = a.x + dx / 3
  const c2x = a.x + (2 * dx) / 3
  return {
    id: `${kind}:${source}>${target}`,
    from: source,
    to: target,
    kind,
    d: `M${a.x},${a.y} C${c1x},${a.y - lift} ${c2x},${b.y - lift} ${b.x},${b.y}`,
  }
}

/** The ids on the path from a node up to its root, the node included. */
export function ancestorsOf(layout: MapLayout, id: string): string[] {
  const out: string[] = []
  let current = layout.byId.get(id)
  while (current && !out.includes(current.id)) {
    out.push(current.id)
    current = current.activity.parent_id ? layout.byId.get(current.activity.parent_id) : undefined
  }
  return out
}

/** The ids under a node (children, grandchildren…), the node excluded. */
export function descendantsOf(layout: MapLayout, id: string): string[] {
  const children = new Map<string, string[]>()
  for (const n of layout.nodes) {
    const p = n.activity.parent_id
    if (p) children.set(p, [...(children.get(p) ?? []), n.id])
  }
  const out: string[] = []
  const walk = (current: string) => {
    for (const child of children.get(current) ?? []) {
      if (!out.includes(child)) {
        out.push(child)
        walk(child)
      }
    }
  }
  walk(id)
  return out
}

// --- the path of one activity -------------------------------------------------------

export type PathRole = 'you' | 'chain' | 'self' | 'depends' | 'dependent'

export interface PathNode {
  id: string
  x: number
  y: number
  role: PathRole
  name: string
  kind: string
}

export interface PathLayout {
  width: number
  height: number
  nodes: PathNode[]
  edges: { id: string; d: string; kind: 'spawn' | 'uses' | 'depends' }[]
  /** The axis runs top to bottom: labels sit beside each node. */
  vertical: boolean
}

const STEP = 132
const LANE = 92

/**
 * The explain mode on its own: the chain from the person (or the root) to the
 * activity along one axis, what it depends on behind it and what uses it
 * fanning out after it. `vertical` turns the axis down for a phone.
 */
export function pathLayout(
  chain: { id: string; name: string; kind: string }[],
  startedByYou: boolean,
  depends: { id: string; name: string; kind: string }[],
  dependents: { id: string; name: string; kind: string }[],
  vertical: boolean,
): PathLayout {
  const nodes: PathNode[] = []
  const edges: PathLayout['edges'] = []
  const at = (along: number, across: number) => (vertical ? { x: 60 + across * 150, y: 40 + along * STEP * 0.8 } : { x: 50 + along * STEP, y: 46 + across * LANE })
  const links: { a: PathNode; b: PathNode; kind: 'spawn' | 'uses' | 'depends'; id: string }[] = []
  const link = (a: PathNode, b: PathNode, kind: 'spawn' | 'uses' | 'depends', id: string) => links.push({ a, b, kind, id })
  let along = 0
  let previous: PathNode | null = null
  if (startedByYou) {
    const you: PathNode = { id: '__you__', ...at(along++, 0), role: 'you', name: 'You', kind: 'you' }
    nodes.push(you)
    previous = you
  }
  chain.forEach((c, index) => {
    const self = index === chain.length - 1
    const node: PathNode = { id: c.id, ...at(along++, 0), role: self ? 'self' : 'chain', name: c.name, kind: c.kind }
    nodes.push(node)
    if (previous) link(previous, node, 'spawn', `spawn:${previous.id}>${node.id}`)
    previous = node
  })
  const self = previous
  const selfAlong = along - 1
  dependents.slice(0, 4).forEach((d, i) => {
    if (!self) return
    const position = vertical ? at(along, 1 + i * 0.9) : at(along, i - (Math.min(4, dependents.length) - 1) / 2)
    const node: PathNode = { id: d.id, ...position, role: 'dependent', name: d.name, kind: d.kind }
    nodes.push(node)
    link(self, node, 'uses', `uses:${self.id}>${node.id}`)
  })
  depends.slice(0, 3).forEach((d, i) => {
    if (!self) return
    const node: PathNode = { id: d.id, ...at(selfAlong, 1 + i * 0.9), role: 'depends', name: d.name, kind: d.kind }
    nodes.push(node)
    link(node, self, 'depends', `dep:${node.id}>${self.id}`)
  })
  const minX = Math.min(...nodes.map((n) => n.x))
  const minY = Math.min(...nodes.map((n) => n.y))
  for (const n of nodes) {
    n.x += 50 - minX
    n.y += 40 - minY
  }
  for (const { a, b, kind, id } of links) {
    edges.push({
      id,
      kind,
      d: vertical
        ? `M${a.x},${a.y + 24} C${a.x},${(a.y + b.y) / 2} ${b.x},${(a.y + b.y) / 2} ${b.x},${b.y - 24}`
        : `M${a.x + 24},${a.y} C${(a.x + b.x) / 2},${a.y} ${(a.x + b.x) / 2},${b.y} ${b.x - 24},${b.y}`,
    })
  }
  const maxX = Math.max(...nodes.map((n) => n.x)) + 70
  const maxY = Math.max(...nodes.map((n) => n.y)) + 56
  return { width: vertical ? maxX + 110 : maxX, height: maxY, nodes, edges, vertical }
}
