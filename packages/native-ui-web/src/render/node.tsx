/**
 * One node of the tree as React: `NodeView` subscribes to the node and draws
 * it with the component registered for its type; `Children` draws a slot.
 * Component modules register themselves in `registry` (render/components.ts
 * puts them all in), so this module imports none of them.
 */

import { memo, type ReactNode, useContext } from 'react'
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
  const C = registry[name] ?? Unknown
  return <C p={p} parent={parent} />
})

/** Types a list template can't hold (design §5.5): one node draws every row, and these keep state of their own. */
const NOT_IN_TEMPLATES = new Set(['TextField', 'List', 'RemoteScreen', 'Sheet', 'Lanes'])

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

/** A type this host does not know: a neutral placeholder. */
function Unknown({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  host.logOnce(`type:${p.node.type}`, `unknown node type ${p.node.type}: drawn as a placeholder`)
  return <Placeholder p={p} parent={parent} why={`Unsupported component (tag ${p.node.type})`} />
}
