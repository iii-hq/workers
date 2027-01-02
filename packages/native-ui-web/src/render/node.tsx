/**
 * One node of the tree as React: `NodeView` subscribes to the node and draws
 * it with the component registered for its type; `Children` draws a slot.
 * Component modules register themselves in `registry` (render/components.ts
 * puts them all in), so this module imports none of them.
 */

import { memo, type ReactNode, useContext } from 'react'
import { catalog, propByName, typesByTag, typeTag } from '../host/catalog'
import type { HostNode } from '../host/tree'
import { common, ItemContext, ParentContext, type ParentKind, type Props, propsOf, useHost, useNode } from './core'

/** What a type's component gets: its props (read for the row being drawn) and how its parent lays it out. */
export interface NodeProps {
  p: Props
  parent: ParentKind
}

export type NodeComponent = (props: NodeProps) => ReactNode

/** Type name → component. */
export const registry: Record<string, NodeComponent> = {}

export function register(components: Record<string, NodeComponent>): void {
  Object.assign(registry, components)
}

/** A node by id, drawn by its type's component; nothing when it is gone or `visible` is false. */
export const NodeView = memo(function NodeView({ id }: { id: number }): ReactNode {
  const host = useHost()
  const node = useNode(id)
  const scope = useContext(ItemContext)
  const parent = useContext(ParentContext)
  if (!node) return null
  const p = propsOf(node, scope?.item ?? null)
  if (p.raw('visible') === false) return null
  const name = host.typeName(node.type)
  if (scope && NOT_IN_TEMPLATES.has(name)) {
    host.logOnce(`template:${name}`, `${name} can't be in a list template: a neutral placeholder draws it`)
    return <Placeholder p={p} parent={parent} why="not in a list template" />
  }
  noteNewer(host, node, name)
  const C = registry[name] ?? Unknown
  return <C p={p} parent={parent} />
})

/** What this host may lack: catalogues 5, 6, 9 and 10 on. Of 13 it draws all. */
const NEWER = /^Catalogue (?:5|6|9|1[0-2])\b/
/** The props of those that are drawn here, by type; HtmlView, all of catalogue 6, is too, and so is Timeline. */
const DRAWN: Record<string, string[]> = {
  Chart: ['tones', 'zeros'],
  Meter: ['selected', 'tones'],
  Timeline: ['nowLabel'],
  Image: ['file', 'aspect', 'anchor'],
  Text: ['size'],
  Scroll: ['snap', 'at'],
  Button: ['keys'],
  ListRow: ['time', 'zone', 'timeTone', 'hue', 'depth', 'expandable', 'expanded', 'subtitleTone', 'titleLines'],
}
/** What those added to a type this host draws, by type and prop (or slot), and it doesn't draw. */
const NOT_DRAWN = new Map(
  catalog.types.map((t) => [
    t.tag,
    {
      props: new Map(
        t.props.filter((p) => NEWER.test(p.doc ?? '') && !DRAWN[t.name]?.includes(p.name)).map((p) => [p.tag, p.name]),
      ),
      slots: new Map(t.slots.filter((s) => NEWER.test(s.doc ?? '')).map((s) => [s.slot, s.name])),
    },
  ]),
)

const chartKind = {
  tag: propByName(typeTag('Chart'), 'kind')?.tag as number,
  bar: catalog.enums.chartKind.indexOf('bar'),
}

/** Says once what a picture of this node lacks, so that nobody takes it for the whole of it. */
function noteNewer(host: ReturnType<typeof useHost>, node: HostNode, name: string): void {
  const newer = NOT_DRAWN.get(node.type)
  if (!newer?.props.size && !newer?.slots.size) return
  const said = [...node.props.keys()].map((tag) => newer.props.get(tag))
  said.push(...[...node.slots.keys()].map((slot) => newer.slots.get(slot)))
  // Of a line and an area catalogue 8 gave the way ahead its drawing; only the bars' is missing.
  const line = name === 'Chart' && node.props.get(chartKind.tag) !== chartKind.bar
  for (const it of said) {
    if (it && !(line && it === 'ahead'))
      host.logOnce(`newer:${name}.${it}`, `${name}.${it} is not drawn in the browser preview: the iii app draws it`)
  }
}

/** Types a list template can't hold (design §5.5): one node draws every row, and these keep state of their own. */
const NOT_IN_TEMPLATES = new Set([
  'TextField',
  'MessageField',
  'List',
  'RemoteScreen',
  'Sheet',
  'Lanes',
  'Tiles',
  'Spine',
])

function Placeholder({ p, parent, why }: NodeProps & { why: string }): ReactNode {
  return (
    <div {...common(p, parent, 'nui-unknown')} title={why}>
      {why}
    </div>
  )
}

/** The children of `slot`, laid out as `parent` says (a Column's are `column`). */
export function Children({ node, slot, parent }: { node: HostNode; slot: number; parent: ParentKind }): ReactNode {
  const ids = node.slots.get(slot)
  if (!ids?.length) return null
  return (
    <ParentContext.Provider value={parent}>
      {ids.map((id) => (
        <NodeView key={id} id={id} />
      ))}
    </ParentContext.Provider>
  )
}

/** The ids of a slot. */
export function slotIds(node: HostNode, slot: number): number[] {
  return node.slots.get(slot) ?? []
}

/** A type this host doesn't draw (much of what catalogues 5 and 6 added) or doesn't know: its name in its place. */
function Unknown({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const name = typesByTag.get(p.node.type)?.name
  const why = name ? `${name}: only in the iii app` : `Unsupported component (tag ${p.node.type})`
  host.logOnce(
    `type:${p.node.type}`,
    name ? `${name} is not drawn in the browser preview` : `unknown node type ${p.node.type}`,
  )
  return <Placeholder p={p} parent={parent} why={why} />
}
