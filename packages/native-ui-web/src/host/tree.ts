/**
 * The host side of the tree: applies VM → host ops the way the app's UiTree
 * does (design §5.3, §5.5, §5.6), records what breaks the SDK's guarantees
 * (create before use, inserts of detached nodes, indexes in range, no node
 * left detached at the end of a batch, bindings only in templates) without
 * throwing, and tells the renderer which nodes changed. A port of the test
 * harness's `HostTree` (`@iii-dev/native-ui/testing`) that runs in a browser.
 */

import { Field, LOOKS } from '@iii-dev/native-ui/field'
import {
  BINDING_KEY,
  checkValue,
  isBinding,
  type Json,
  propByName,
  propOf,
  readableValue,
  slotName,
  slotSpec,
  typesByName,
  typesByTag,
  wireValue,
} from './catalog'

const TEXT_FIELD = typesByName.get('TextField')!.tag
/** Catalogue 13: its text, its caret and what is drawn over it are a {@link Field}, by the SDK's own rules. */
const MESSAGE_FIELD = typesByName.get('MessageField')!.tag
const LOOK = propByName(MESSAGE_FIELD, 'look')!.tag
const LIST = typesByName.get('List')!.tag
/** Catalogue 5: a DataGrid's rows come as a List's items do, by listSplice. */
const DATA_GRID = typesByName.get('DataGrid')?.tag
/** Catalogue 12: a Mosaic's pieces too. */
const MOSAIC = typesByName.get('Mosaic')?.tag
/** Catalogue 7: the prop of a type whose every write is a request, also one with the value it had. */
const ASKS = new Map(
  [
    ['Canvas', 'view'],
    ['HtmlView', 'page'],
  ].flatMap(([type, prop]) => {
    const tag = typesByName.get(type)?.tag
    return tag === undefined ? [] : [[tag, propByName(tag, prop)?.tag] as const]
  }),
)
const holdsItems = (type: number) => type === LIST || type === DATA_GRID || type === MOSAIC

export interface HostNode {
  readonly id: number
  readonly type: number
  /** Wire values by prop tag (enum indexes, bindings as `{"$item": path}`). */
  props: Map<number, Json>
  /** Child ids by slot. */
  slots: Map<number, number[]>
  parent: { id: number; slot: number } | null
  /** A List's items (`listSplice`). */
  items?: JsonObjectItem[]
  /** A TextField's text and the person's edit count (design §5.6). */
  text?: string
  count?: number
  /** A TextField in an IME composition: the script's writes are dropped meanwhile. */
  composing?: boolean
  /** A MessageField's text, count, caret and runs, and how many writes of the script landed. */
  field?: Field
  writes?: number
  /** How many times the script asked for a Canvas's view or an HtmlView's page: each write is a request, the same value too. */
  asked?: number
  /** Bumped on every change of this node (its props, slots or items). */
  version: number
}

export type JsonObjectItem = { [key: string]: Json }

/** A node in named form (the harness's `tree()` shape, the conformance files' `tree`). */
export interface NodeView {
  type: string
  id: number
  props?: Record<string, Json | undefined>
  slots?: Record<string, NodeView[]>
  items?: JsonObjectItem[]
}

export class HostTree {
  readonly nodes = new Map<number, HostNode>()
  /** Page instance → root node id. */
  readonly roots = new Map<number, number>()
  /** Writes into a TextField or a MessageField the host dropped (the person typed after the script's count). */
  readonly droppedWrites: { node: number; text: string; count: number; hostCount: number; hostText: string }[] = []
  /** Looks of a MessageField that were for another text. */
  readonly droppedLooks: { node: number; count: number; hostCount: number; hostText: string }[] = []
  readonly violations: string[] = []
  private touched = new Set<number>()
  /** Nodes changed since the last `takeChanged()`. */
  private changed = new Set<number>()
  private rootsChanged = false

  constructor(private readonly onViolation: (problem: string) => void = () => {}) {}

  private violation(problem: string): void {
    this.violations.push(problem)
    this.onViolation(problem)
  }

  private node(id: number, op: string): HostNode | undefined {
    const n = this.nodes.get(id)
    if (!n) this.violation(`${op}: node ${id} does not exist`)
    return n
  }

  private bump(n: HostNode): void {
    n.version++
    this.changed.add(n.id)
  }

  /** Applies one VM → host entry (codes 1–8; requests and ready are the host's). */
  apply(e: Json[]): void {
    switch (e[0]) {
      case 1: {
        const [, id, type] = e as [number, number, number]
        if (!Number.isInteger(id) || id <= 0) {
          this.violation(`create: bad id ${id}`)
          return
        }
        if (this.nodes.has(id)) {
          this.violation(`create: node ${id} exists`)
          return
        }
        if (!typesByTag.has(type)) this.violation(`create: unknown type ${type} (drawn as Unknown)`)
        const n: HostNode = { id, type, props: new Map(), slots: new Map(), parent: null, version: 0 }
        if (type === TEXT_FIELD) {
          n.text = ''
          n.count = 0
        }
        if (type === MESSAGE_FIELD) n.field = new Field()
        if (holdsItems(type)) n.items = []
        this.nodes.set(id, n)
        this.touched.add(id)
        this.changed.add(id)
        return
      }
      case 2: {
        const [, id, tag, value] = e as [number, number, number, Json]
        const n = this.node(id, 'set')
        if (!n) return
        const prop = propOf(n.type, tag)
        if (!prop) {
          this.violation(`set: ${typesByTag.get(n.type)?.name} has no prop ${tag}`)
          return
        }
        if (value === undefined) {
          this.violation(`set: no value for ${prop.name} of node ${id}`)
          return
        }
        const problem = checkValue(prop, value)
        if (problem) {
          this.violation(`set: ${prop.name} of node ${id} is ${problem}: ${JSON.stringify(value)}`)
          return
        }
        if ((n.type === TEXT_FIELD || n.field) && tag === 16) {
          this.writeText(n, value)
          return
        }
        if (n.field && tag === LOOK) {
          this.look(n, n.field, value as Parameters<Field['look']>[0])
          return
        }
        if (value === null) n.props.delete(tag)
        else n.props.set(tag, value)
        if (isBinding(value)) this.touched.add(id)
        if (tag === ASKS.get(n.type)) n.asked = (n.asked ?? 0) + 1
        this.bump(n)
        return
      }
      case 3: {
        const [, parentId, slot, index, childId] = e as number[]
        const parent = this.node(parentId, 'insert')
        const child = this.node(childId, 'insert')
        if (!parent || !child) return
        if (child.parent) {
          this.violation(`insert: node ${childId} is attached to ${child.parent.id}`)
          return
        }
        if ([...this.roots.values()].includes(childId)) {
          this.violation(`insert: node ${childId} is a page root`)
          return
        }
        if (!slotSpec(parent.type, slot)) {
          this.violation(`insert: ${typesByTag.get(parent.type)?.name} has no slot ${slot}`)
          return
        }
        const list = this.slot(parent, slot)
        if (!Number.isInteger(index) || index < 0 || index > list.length) {
          this.violation(`insert: index ${index} out of 0..${list.length} in ${parentId}/${slot}`)
          return
        }
        if (this.isAncestor(childId, parent)) {
          this.violation(`insert: node ${childId} would contain itself`)
          return
        }
        list.splice(index, 0, childId)
        child.parent = { id: parentId, slot }
        this.bump(parent)
        return
      }
      case 4: {
        const [, parentId, slot, from, to] = e as number[]
        const parent = this.node(parentId, 'move')
        if (!parent) return
        const list = this.slot(parent, slot)
        if (!(from >= 0 && from < list.length && to >= 0 && to < list.length)) {
          this.violation(`move: ${from} → ${to} out of range in ${parentId}/${slot} (${list.length})`)
          return
        }
        const [id] = list.splice(from, 1)
        list.splice(to, 0, id)
        this.bump(parent)
        return
      }
      case 5: {
        const [, parentId, slot, index] = e as number[]
        const parent = this.node(parentId, 'remove')
        if (!parent) return
        const list = this.slot(parent, slot)
        if (!(index >= 0 && index < list.length)) {
          this.violation(`remove: index ${index} out of range in ${parentId}/${slot} (${list.length})`)
          return
        }
        const [id] = list.splice(index, 1)
        const child = this.nodes.get(id)
        if (child) child.parent = null
        this.touched.add(id)
        this.bump(parent)
        return
      }
      case 6: {
        const [, id] = e as number[]
        const n = this.node(id, 'destroy')
        if (!n) return
        if (n.parent) this.violation(`destroy: node ${id} is still attached to ${n.parent.id}`)
        if ([...this.roots.values()].includes(id)) this.violation(`destroy: node ${id} is a page root`)
        this.free(n)
        return
      }
      case 7: {
        const [, page, id] = e as number[]
        if (!Number.isInteger(page) || page <= 0) {
          this.violation(`root: bad page ${page}`)
          return
        }
        const old = this.roots.get(page)
        if (id === 0) {
          this.roots.delete(page)
        } else {
          const n = this.node(id, 'root')
          if (!n) return
          if (n.parent) {
            this.violation(`root: node ${id} is attached to ${n.parent.id}`)
            return
          }
          this.roots.set(page, id)
        }
        if (old !== undefined && old !== id) this.touched.add(old)
        this.rootsChanged = true
        return
      }
      case 8: {
        const [, id, start, deleteCount, items] = e as [number, number, number, number, Json]
        const n = this.node(id, 'listSplice')
        if (!n) return
        if (!holdsItems(n.type) || !n.items) {
          this.violation(`listSplice: node ${id} is not a List, a Mosaic or a DataGrid`)
          return
        }
        if (!Array.isArray(items)) {
          this.violation('listSplice: items is not an array')
          return
        }
        if (!(start >= 0 && start <= n.items.length && deleteCount >= 0 && start + deleteCount <= n.items.length)) {
          this.violation(`listSplice: ${start}+${deleteCount} out of range (${n.items.length})`)
          return
        }
        if (items.some((it) => !it || typeof it !== 'object' || Array.isArray(it))) {
          this.violation('listSplice: every item is a JSON object')
          return
        }
        // A new array: the renderer compares item lists by identity.
        const next = n.items.slice()
        next.splice(start, deleteCount, ...(items as JsonObjectItem[]))
        n.items = next
        // A List and a Mosaic name their key field (prop 16); a DataGrid's rows are {key, cells}.
        const keyField = n.type !== DATA_GRID ? ((n.props.get(16) as string | undefined) ?? 'key') : 'key'
        const keys = next.map((it) => it[keyField])
        if (new Set(keys).size !== keys.length) this.violation(`listSplice: duplicate keys in node ${id}`)
        this.bump(n)
        return
      }
      default:
        this.violation(`unknown VM → host code ${e[0]}`)
    }
  }

  /** The guarantees at the end of a batch: no node left detached, bindings only inside templates. */
  endOfMessage(): void {
    const roots = new Set(this.roots.values())
    for (const id of this.touched) {
      const n = this.nodes.get(id)
      if (!n) continue
      if (!n.parent && !roots.has(id)) this.violation(`node ${id} ended the batch detached without a destroy`)
      for (const [tag, value] of n.props) {
        if (isBinding(value) && !this.inTemplate(n)) {
          this.violation(`node ${id}: ${propOf(n.type, tag)?.name} is bound outside a List template`)
        }
      }
    }
    this.touched.clear()
  }

  /** The nodes changed since the last call, and whether a page root changed. */
  takeChanged(): { nodes: Set<number>; roots: boolean } {
    const out = { nodes: this.changed, roots: this.rootsChanged }
    this.changed = new Set()
    this.rootsChanged = false
    return out
  }

  /** A script write into a TextField: applied only when its count is the host's (and not mid-composition). */
  private writeText(n: HostNode, value: Json): void {
    const [text, count] = value as [string, number]
    if (n.field) {
      const { field } = n
      if (field.write(value as unknown as Parameters<Field['write']>[0])) {
        n.writes = (n.writes ?? 0) + 1
        this.bump(n)
      } else {
        this.droppedWrites.push({ node: n.id, text, count, hostCount: field.count, hostText: field.text })
      }
      return
    }
    if (count === n.count && !n.composing) {
      if (n.text !== text) {
        n.text = text
        this.bump(n)
      }
    } else {
      this.droppedWrites.push({ node: n.id, text, count, hostCount: n.count ?? 0, hostText: n.text ?? '' })
    }
  }

  private look(n: HostNode, field: Field, look: Parameters<Field['look']>[0]): void {
    if (field.look(look)) this.bump(n)
    else if (look) {
      this.droppedLooks.push({ node: n.id, count: look[1], hostCount: field.count, hostText: field.text })
    }
  }

  /** Something happened to the field of a node: it is drawn again. */
  touch(id: number): void {
    const n = this.nodes.get(id)
    if (n) this.bump(n)
  }

  /** The person edited a TextField: its count goes up; returns the new count. */
  edit(id: number, text: string): number {
    const n = this.nodes.get(id)
    if (!n) return 0
    n.count = (n.count ?? 0) + 1
    n.text = text
    this.bump(n)
    return n.count
  }

  /** The host shows a change before the script confirms it (a Switch, a Segmented): a local prop write. */
  setLocal(id: number, tag: number, value: Json): void {
    const n = this.nodes.get(id)
    if (!n) return
    if (value === null) n.props.delete(tag)
    else n.props.set(tag, value)
    this.bump(n)
  }

  /** A page instance left the deck: the host forgets its root (the script destroys it). */
  dropRoot(page: number): number | undefined {
    const id = this.roots.get(page)
    this.roots.delete(page)
    if (id !== undefined) this.touched.add(id)
    this.rootsChanged = true
    return id
  }

  children(n: HostNode, slot: number): number[] {
    return n.slots.get(slot) ?? EMPTY
  }

  private slot(n: HostNode, slot: number): number[] {
    let list = n.slots.get(slot)
    if (!list) {
      list = []
      n.slots.set(slot, list)
    }
    return list
  }

  private isAncestor(id: number, of: HostNode): boolean {
    for (let cur: HostNode | undefined = of; cur; cur = cur.parent ? this.nodes.get(cur.parent.id) : undefined) {
      if (cur.id === id) return true
    }
    return false
  }

  private free(n: HostNode): void {
    this.nodes.delete(n.id)
    this.changed.add(n.id)
    if (n.parent) {
      const parent = this.nodes.get(n.parent.id)
      const list = parent?.slots.get(n.parent.slot)
      if (parent && list) {
        list.splice(list.indexOf(n.id), 1)
        this.bump(parent)
      }
    }
    for (const list of n.slots.values()) {
      for (const id of list) {
        const c = this.nodes.get(id)
        if (c) {
          c.parent = null
          this.free(c)
        }
      }
    }
  }

  /** Whether the node sits inside a List template (slots 1–4 of a List). */
  inTemplate(n: HostNode): boolean {
    for (let cur: HostNode | undefined = n; cur?.parent; cur = this.nodes.get(cur.parent.id)) {
      const parent = this.nodes.get(cur.parent.id)
      if (parent && slotSpec(parent.type, cur.parent.slot)?.template) return true
    }
    return false
  }

  /**
   * A subtree from its named form (the inverse of `view`), through the same ops as the wire, so what the
   * catalogue refuses is a violation here too: enum names become indexes, event names the events mask, a
   * TextField's `value` its text, a List's `items` its items. Returns the root's id, or null when its type is
   * unknown. A still (`NativeUiStill`) draws such a tree with no VM.
   */
  load(view: NodeView): number | null {
    const type = typesByName.get(view.type)
    if (!type) {
      this.violation(`load: unknown type ${view.type}`)
      return null
    }
    this.apply([1, view.id, type.tag])
    const n = this.nodes.get(view.id)
    if (!n || n.type !== type.tag) return null
    for (const [name, value] of Object.entries(view.props ?? {})) {
      if (value === undefined) continue
      if (n.type === TEXT_FIELD && name === 'value') {
        n.text = typeof value === 'string' ? value : ''
        continue
      }
      if (n.field && LOADED.has(name)) continue
      const prop = propByName(n.type, name)
      if (!prop) {
        this.violation(`load: ${view.type} has no prop ${name}`)
        continue
      }
      this.apply([2, n.id, prop.tag, wireValue(prop, value)])
    }
    if (n.field) loadField(n.field, view.props ?? {})
    for (const [name, children] of Object.entries(view.slots ?? {})) {
      const slot = type.slots.find((s) => s.name === name)
      if (!slot) {
        this.violation(`load: ${view.type} has no slot ${name}`)
        continue
      }
      for (const child of children) {
        const id = this.load(child)
        if (id !== null) this.apply([3, n.id, slot.slot, this.slot(n, slot.slot).length, id])
      }
    }
    if (holdsItems(n.type) && view.items) n.items = view.items.map((it) => ({ ...it }))
    return n.id
  }

  /** One node and its subtree in named form (the harness's `tree()`). */
  view(id: number): NodeView | null {
    const n = this.nodes.get(id)
    if (!n) return null
    const out: NodeView = { type: typesByTag.get(n.type)?.name ?? `Unknown(${n.type})`, id }
    const props: Record<string, Json | undefined> = {}
    for (const [tag, value] of [...n.props].sort((a, b) => a[0] - b[0])) {
      const prop = propOf(n.type, tag)
      props[prop?.name ?? tag] = readableValue(prop, value)
    }
    if (n.type === TEXT_FIELD) props.value = n.text
    if (n.field) {
      props.value = n.field.text
      props.caret = [...n.field.caret]
      props.look = n.field.runs.map(([from, to, look]) => ({ from, to, as: LOOKS[look] }))
    }
    if (Object.keys(props).length) out.props = props
    const slots: Record<string, NodeView[]> = {}
    for (const [slot, list] of [...n.slots].sort((a, b) => a[0] - b[0])) {
      if (list.length) slots[slotName(n.type, slot)] = list.map((c) => this.view(c)).filter((v): v is NodeView => !!v)
    }
    if (Object.keys(slots).length) out.slots = slots
    if (n.items) out.items = n.items
    return out
  }
}

/** What a MessageField's named form has of its text: its value, its caret (no prop) and its look. */
const LOADED = new Set(['value', 'caret', 'look'])

function loadField(field: Field, { value, caret, look }: Record<string, Json | undefined>): void {
  field.write([typeof value === 'string' ? value : '', 0, caret as [number, number] | undefined])
  const runs = (Array.isArray(look) ? look : []) as { from: number; to: number; as: string }[]
  field.look([runs.map((r) => [r.from, r.to, LOOKS.indexOf(r.as)]), 0])
}

const EMPTY: number[] = []

/** Reads a dotted path of an item (`meta.host`); undefined when a step is missing. */
export function itemPath(item: Json | undefined, path: string): Json | undefined {
  let value: Json | undefined = item
  for (const key of path.split('.')) {
    value = value !== null && typeof value === 'object' && !Array.isArray(value) ? value[key] : undefined
    if (value === undefined) return undefined
  }
  return value
}

export { BINDING_KEY }
