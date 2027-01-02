/**
 * Templated lists (design §5.5, §10.3). A `List` has no node per item: it
 * has up to four template subtrees whose props may be bound to item fields
 * (`{"$item": "path"}`), and its items live on the host, kept in sync with
 * `listSplice`. `createList` is the data source; one source can feed the
 * List of any page.
 */

import { createRenderEffect, createSignal, type JSX, onCleanup, untrack } from 'solid-js'
import { applyProps, applySlots } from './components'
import { ENUMS, type EnumName, OP, type Tone, type ValueKind } from './generated/catalog'
import { EVENTS } from './generated/events'
import * as LIMITS from './generated/limits'
import type { DataGridBaseProps, ListBaseProps, MosaicBaseProps } from './generated/props'
import { insert } from './renderer'
import { diffItems, sameJson } from './runtime/diff'
import {
  boxValue,
  createNode,
  ELEMENT,
  type ElementNode,
  isBinding,
  nodeById,
  propSpecOf,
  ROW_BINDING,
  resendProp,
  setNamedProp,
  slotContainer,
  slotsOf,
  warnOnce,
} from './runtime/tree'
import { isVmStop, push, reportError } from './runtime/wire'
import type { Bound, DroppedOnto, GridSummary, JsonValue, Prop, ValueOption } from './types'

export interface ListSource<T extends object> {
  /** The item field holding its key (a string or a number, unique). */
  readonly keyField: string
  /** The item field holding 0..3: which template draws it; null = always the first. */
  readonly kindField: string | null
  /** The items now (reactive). Treat them as immutable: change them through this source. */
  items(): readonly T[]
  /** Replaces every item; only the positions that changed go to the host. */
  set(items: readonly T[]): void
  /** Array.prototype.splice over the items. */
  splice(start: number, deleteCount: number, ...items: T[]): T[]
  /** Merges `patch` into the item with `key`; false when there is none. */
  update(key: unknown, patch: Partial<T>): boolean
  /** Removes the item with `key`; false when there is none. */
  remove(key: unknown): boolean
  get(key: unknown): T | undefined
}

const VIEWS = Symbol('views')
const RAW = Symbol('raw')

export function createList<T extends object>(options: {
  key: keyof T & string
  kind?: keyof T & string
  items?: readonly T[]
}): ListSource<T> {
  const keyField = options.key
  const kindField = options.kind ?? null
  let items: readonly T[] = [...(options.items ?? [])]
  let index: Map<unknown, number> | null = null
  const [version, bump] = createSignal(0)
  const views = new Set<ElementNode>()
  const keyOf = (item: T) => (item as Record<string, unknown>)[keyField]

  const apply = (start: number, deleteCount: number, added: T[]): T[] => {
    const next = items.slice()
    const removed = next.splice(start, deleteCount, ...added)
    if (next.length > LIMITS.maxListItems) warnOnce(`a List has more than ${LIMITS.maxListItems} items`)
    items = next
    index = null
    for (const node of views) {
      if (!node.live) continue
      if (node.list?.splice) node.list.splice(start, deleteCount, added)
      else push([OP.listSplice, node.id, start, deleteCount, wireItems(node, added)])
    }
    return removed
  }
  const changed = () => bump((v) => v + 1)
  const find = (key: unknown): number => {
    if (!index) {
      const map = new Map<unknown, number>()
      for (let i = 0; i < items.length; i++) map.set(keyOf(items[i]), i)
      index = map
    }
    return index.get(key) ?? -1
  }

  const source: ListSource<T> & { [VIEWS]: Set<ElementNode>; [RAW]: () => readonly T[] } = {
    keyField,
    kindField,
    items() {
      version()
      return items
    },
    set(all) {
      if (new Set(all.map(keyOf)).size !== all.length) {
        warnOnce(`a List got the same ${keyField} twice; pass its items through lastPerKey`)
      }
      const ops = diffItems(items, all, keyOf)
      for (const [start, del, added] of ops) apply(start, del, added)
      if (ops.length) changed()
    },
    splice(start, deleteCount, ...added) {
      const len = items.length
      const s = start < 0 ? Math.max(len + start, 0) : Math.min(start, len)
      const d = Math.min(Math.max(deleteCount, 0), len - s)
      if (!d && !added.length) return []
      const removed = apply(s, d, added)
      changed()
      return removed
    },
    update(key, patch) {
      const i = find(key)
      if (i < 0) return false
      const next = { ...items[i], ...patch }
      if (!sameJson(next, items[i])) {
        apply(i, 1, [next])
        changed()
      }
      return true
    },
    remove(key) {
      const i = find(key)
      if (i < 0) return false
      apply(i, 1, [])
      changed()
      return true
    },
    get(key) {
      const i = find(key)
      return i < 0 ? undefined : items[i]
    },
    [VIEWS]: views,
    [RAW]: () => items,
  }
  return source
}

type Internal<T extends object> = ListSource<T> & { [VIEWS]: Set<ElementNode>; [RAW]: () => readonly T[] }

export interface ListProps<T extends object> extends Omit<ListBaseProps, 'children'> {
  source: ListSource<T>
  /**
   * Up to four row templates, each called once with `row`, whose fields are
   * bindings to the item's fields. Handlers inside a template get the item
   * as their first argument.
   */
  templates: ReadonlyArray<(row: Bound<T>) => JSX.Element>
}

/**
 * A handler with arguments inside a List template, typed: the host calls it
 * with the item first, then the event's arguments, while the prop's type
 * lists only the arguments. `onLink={itemHandler((c: Comment, href: string) => open(c, href))}`.
 * (An argument-less handler needs none: `onPress={(item: Tab) => …}`.)
 */
export function itemHandler<T, A extends unknown[]>(handler: (item: T, ...args: A) => void): (...args: A) => void {
  return handler as unknown as (...args: A) => void
}

/** A binding to `path` that also binds deeper paths (`row.a.b`). */
function binding(path: string): unknown {
  return new Proxy(
    {},
    {
      get(_, key) {
        if (key === '$item') return path
        if (key === 'toJSON') return () => ({ $item: path })
        if (key === ROW_BINDING) return true
        if (typeof key === 'symbol') return undefined
        return binding(`${path}.${key}`)
      },
    },
  )
}

function rowProxy<T>(): Bound<T> {
  return new Proxy(
    {},
    {
      get(_, key) {
        if (typeof key === 'symbol' || key === 'toJSON' || key === 'then') return undefined
        return binding(key)
      },
    },
  ) as Bound<T>
}

/** A field bound to a `value` prop, among those bound to an enum. */
const BOXED = 'value'

/**
 * The item fields the host reads in another form than the script's: path →
 * the enum its prop takes, or {@link BOXED} for a ValueView's or a Diff's.
 */
function wireFields(node: ElementNode): Map<string, EnumName | typeof BOXED> {
  const fields = new Map<string, EnumName | typeof BOXED>()
  const plain = new Set<string>()
  const visit = (n: ElementNode) => {
    for (const [tag, value] of n.props) {
      if (!isBinding(value)) continue
      const spec = propSpecOf(n, tag)
      if (spec?.[1] === 'value') {
        fields.set(value.$item, BOXED)
        continue
      }
      plain.add(value.$item)
      if (spec?.[1] !== 'enum') continue
      const enumName = spec[3] as EnumName
      const had = fields.get(value.$item)
      if (had === BOXED) continue
      if (had && had !== enumName) {
        warnOnce(`List: the item field ${value.$item} is bound to a ${had} and a ${enumName} prop; it goes as a ${had}`)
      } else fields.set(value.$item, enumName)
    }
    for (const c of n.children) if (c.kind === ELEMENT) visit(c)
    for (const slot of n.slots) if (slot) for (const c of slot.children) if (c.kind === ELEMENT) visit(c)
  }
  for (const [, [slot, , template]] of Object.entries(slotsOf(node))) {
    if (!template) continue
    for (const c of node.slots[slot]?.children ?? []) if (c.kind === ELEMENT) visit(c)
  }
  for (const [path, form] of fields) {
    if (form !== BOXED) continue
    for (const other of plain) {
      if (other !== path && !other.startsWith(`${path}.`)) continue
      warnOnce(
        `List: the item field ${path} goes to a ValueView or a Diff whole, so ${other} can't be read by another prop: give that one a field of its own`,
      )
    }
  }
  return fields
}

/**
 * The items as the host reads them. A field bound to an enum prop
 * (`hue={row.hue}`) may hold the enum's name, like a plain prop: the host
 * reads an index, so the name goes as its index (an unknown name as null,
 * the prop's default). One bound to a `value` prop goes in its box. The
 * script's items stay as they are.
 */
function wireItems(node: ElementNode, items: readonly unknown[]): unknown[] {
  const fields = wireFields(node)
  if (!fields.size) return items.slice()
  return items.map((item) => {
    let out = item
    for (const [path, form] of fields) out = withWireForm(out, path.split('.'), form, path)
    return out
  })
}

function withWireForm(value: unknown, keys: string[], form: EnumName | typeof BOXED, path: string): unknown {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value
  const [key, ...rest] = keys
  const current = (value as Record<string, unknown>)[key]
  let next: unknown
  if (rest.length) next = withWireForm(current, rest, form, path)
  else if (form === BOXED) {
    if (current === undefined) return value
    next = boxValue(current)
  } else if (typeof current === 'string') {
    const values = ENUMS[form] as readonly string[]
    const index = values.indexOf(current)
    if (index < 0)
      warnOnce(`List: ${JSON.stringify(current)} in the item field ${path} is not one of ${values.join(', ')}`)
    next = index < 0 ? null : index
  } else return value
  return next === current ? value : { ...(value as object), [key]: next }
}

/** A node whose items are `source`'s: they go out once it is live, then what changes of them. */
function follow<T extends object>(node: ElementNode, source: Internal<T>): void {
  node.list = { snapshot: source[RAW], get: (key) => source.get(key), detach: () => source[VIEWS].delete(node) }
  node.onLive = () => {
    const items = source[RAW]()
    if (items.length) push([OP.listSplice, node.id, 0, 0, wireItems(node, items)])
  }
  source[VIEWS].add(node)
  onCleanup(() => source[VIEWS].delete(node))
}

const sourceOf = <T extends object>(what: string, props: { source: ListSource<T> }): Internal<T> => {
  const source = untrack(() => props.source) as Internal<T>
  if (!source?.[VIEWS]) throw new Error(`${what} needs a source made by createList`)
  return source
}

const template = <T extends object>(node: ElementNode, slot: number, of: (row: Bound<T>) => JSX.Element) =>
  insert(
    slotContainer(node, slot),
    untrack(() => of(rowProxy<T>())),
  )

const LIST_OWN = new Set(['source', 'templates', 'onDrop'])

export function List<T extends object>(props: ListProps<T>): JSX.Element {
  const node = createNode('List')
  const source = sourceOf('List', props)
  setNamedProp(node, 'keyField', source.keyField)
  if (source.kindField) setNamedProp(node, 'kindField', source.kindField)
  applyProps(node, props as unknown as Record<string, unknown>, LIST_OWN)
  follow(node, source)
  const p = props as unknown as Record<string, unknown>
  if ('onDrop' in p) {
    // The wire's source is a node id; the handler gets that List's node, the
    // object its `ref` gave (null when it is gone).
    createRenderEffect(() => {
      const onDrop = p.onDrop as ListBaseProps['onDrop']
      setNamedProp(
        node,
        'onDrop',
        typeof onDrop === 'function'
          ? (key: string | number, index: number, from: unknown, onto?: DroppedOnto) =>
              onDrop(key, index, nodeById(from) ?? null, onto)
          : undefined,
      )
    })
  }

  keepsMarks(node)

  const templates = untrack(() => props.templates) ?? []
  if (templates.length > 4) throw new Error('a List has at most 4 templates')
  templates.forEach((of, i) => {
    template(node, 1 + i, of)
  })
  applySlots(node, props as unknown as Record<string, unknown>)
  return node as unknown as JSX.Element
}

// ── Mosaic ──────────────────────────────────────────────────────────────────

export interface MosaicProps<T extends object> extends Omit<MosaicBaseProps, 'children'> {
  /** The items, as a List's: one more is one sent, whatever its place. */
  source: ListSource<T>
  /** What fills a piece, once for all of them, as a List's template (a FileFace, an Image). It has the piece's size. */
  piece: (row: Bound<T>) => JSX.Element
  /** What stands on a piece at its bottom start corner: always on the first, on another under the pointer or the focus. */
  label?: (row: Bound<T>) => JSX.Element
  /** The first piece's buttons, at its bottom end corner, on a wide Mosaic. */
  actions?: (row: Bound<T>) => JSX.Element
}

const MOSAIC_OWN = new Set(['source', 'piece', 'label', 'actions'])

/**
 * Pieces of different sizes that touch (catalogue 12), placed by the app from a rule: the script sends the items and
 * says what a piece looks like, and works out no place. `onSelect(key)` asks for another first piece (`lead`).
 */
export function Mosaic<T extends object>(props: MosaicProps<T>): JSX.Element {
  const node = createNode('Mosaic')
  const source = sourceOf('Mosaic', props)
  setNamedProp(node, 'keyField', source.keyField)
  applyProps(node, props as unknown as Record<string, unknown>, MOSAIC_OWN)
  follow(node, source)
  const { piece, label, actions } = untrack(() => ({ piece: props.piece, label: props.label, actions: props.actions }))
  template(node, 1, piece)
  if (label) template(node, 2, label)
  if (actions) template(node, 3, actions)
  applySlots(node, props as unknown as Record<string, unknown>)
  return node as unknown as JSX.Element
}

// ── DataGrid ────────────────────────────────────────────────────────────────

/** A column of a DataGrid: what the host draws, and how to get its cell out of a row. */
export interface GridColumn<T extends object = any> {
  /** Unique; what `onSort` and `onFilter` give, and the row's field when there is no `value`. */
  id: string
  title: string
  /** A muted word after the title (`number`). */
  detail?: string
  /** How its cells are drawn; missing = by each cell's JSON type. */
  type?: ValueKind
  /** dp, 48 or more; missing = by type. */
  width?: number
  /** For `choice`. */
  options?: readonly ValueOption[]
  /** For `number`. */
  decimals?: number
  /** What a null cell shows (`not yet`). */
  empty?: string
  /** Default true. */
  sortable?: boolean
  /** Under the title: how the column's values are spread. */
  summary?: GridSummary
  /**
   * The row's cell, from the row alone (no signals: it runs again only for
   * the rows that change); missing = the field named `id`. Declare the
   * columns once, outside the component: a new function makes the grid go
   * over every row again.
   */
  value?: (row: T) => JsonValue | undefined
  /**
   * Catalogue 6: the cell's colour in this row, from the row alone as
   * `value` is; null = its usual ink. For a tone that depends on more (the
   * time, a limit the person sets) give a new function when that changes.
   * Never the colour alone: the cell's words say what is wrong.
   */
  tone?: (row: T) => Tone | null | undefined
}

export interface DataGridProps<T extends object> extends DataGridBaseProps {
  /** The rows, as a List's `source`: sorted and filtered by the script. */
  source: ListSource<T>
  /** At most `LIMITS.maxGridColumns`. */
  columns: Prop<readonly GridColumn<T>[]>
}

type Cell = string | number | boolean | null

/** A row as the host reads it. */
interface GridRow {
  key: unknown
  cells: Cell[]
  /** Only when a cell has one. */
  tones?: (Tone | null)[]
}

/** A row's value as a cell: a scalar, a list's length, an object's keys in one line. */
function cellOf(value: unknown): Cell {
  if (value === undefined || value === null || typeof value === 'function') return null
  if (typeof value === 'number' || typeof value === 'boolean') return value
  if (Array.isArray(value)) return value.length
  let text = String(value)
  if (typeof value === 'object') {
    const keys = Object.keys(value)
    text = keys.length ? `{ ${keys.slice(0, 3).join(', ')}${keys.length > 3 ? ', …' : ''} }` : '{ }'
  }
  return text.length > LIMITS.maxGridCellChars ? `${text.slice(0, LIMITS.maxGridCellChars)}…` : text
}

const GRID_OWN = new Set(['source', 'columns'])

/**
 * A table of many rows (catalogue 5): a header with each column's type and
 * spread in a wide window, cards in a compact one. The rows come from a
 * `createList` source, so a change sends only the rows that changed;
 * `onSort(column)` and `onFilter(column, value)` ask, and the script sorts
 * and filters the source. With `checked` (catalogue 6) each row has a box:
 * keep the keys in a signal that `onCheck(keys)` updates, or the boxes go
 * back to it.
 */
export function DataGrid<T extends object>(props: DataGridProps<T>): JSX.Element {
  const node = createNode('DataGrid')
  const source = untrack(() => props.source) as Internal<T>
  if (!source?.[VIEWS]) throw new Error('DataGrid needs a source made by createList')
  applyProps(node, props as unknown as Record<string, unknown>, GRID_OWN)

  let columns: readonly GridColumn<T>[] = []
  /** The columns that every row the host has went out with; null before the first. */
  let asked: typeof columns | null = null
  /** The rows the host has: a column's function may see more than the row, so running it again can't tell them. */
  let rows: GridRow[] = []
  /** Where a column's function throws the cell is empty, and the first error of the lot is reported: the row and the others still go out. */
  const project = (items: readonly unknown[]): GridRow[] => {
    let threw = false
    const ask = <R>(item: unknown, fn?: (item: T) => R): R | undefined => {
      try {
        return fn?.(item as T)
      } catch (err) {
        if (isVmStop(err)) throw err
        if (!threw) reportError(err)
        threw = true
      }
    }
    return untrack(() =>
      items.map((item) => {
        const row: GridRow = {
          key: (item as Record<string, unknown>)[source.keyField],
          cells: columns.map((c) => cellOf(c.value ? ask(item, c.value) : (item as Record<string, unknown>)[c.id])),
        }
        const tones = columns.map((c) => ask(item, c.tone) ?? null)
        if (tones.some(Boolean)) row.tones = tones
        return row
      }),
    )
  }
  const send = (start: number, deleteCount: number, added: GridRow[]) => {
    push([OP.listSplice, node.id, start, deleteCount, added])
  }
  /** Asks every row again; those that changed go out. */
  const askAll = () => {
    const next = project(source[RAW]())
    for (const splice of diffItems(rows, next, (row) => row.key)) send(...splice)
    rows = next
    asked = columns
  }
  createRenderEffect(() => {
    const given = props.columns
    const next = (Array.isArray(given) ? given : []) as readonly GridColumn<T>[]
    if (next.length > LIMITS.maxGridColumns) warnOnce(`a DataGrid has more than ${LIMITS.maxGridColumns} columns`)
    columns = next.slice(0, LIMITS.maxGridColumns)
    setNamedProp(
      node,
      'columns',
      columns.map(({ value: _, tone: __, ...shown }) => shown),
    )
    const same = (c: GridColumn<T>, i: number) =>
      c.id === columns[i].id && c.value === columns[i].value && c.tone === columns[i].tone
    if (node.live && !(asked?.length === columns.length && asked.every(same))) askAll()
  })

  node.list = {
    snapshot: source[RAW],
    get: (key) => source.get(key),
    detach: () => source[VIEWS].delete(node),
    splice(start, deleteCount, added) {
      const next = project(added)
      send(start, deleteCount, next)
      rows.splice(start, deleteCount, ...next)
    },
  }
  node.onLive = () => {
    rows = []
    askAll()
  }
  keepsMarks(node)
  source[VIEWS].add(node)
  onCleanup(() => source[VIEWS].delete(node))
  applySlots(node, props as unknown as Record<string, unknown>)
  return node as unknown as JSX.Element
}

/** The host shows a mark at once: it goes back to `checked` when the script kept another. */
function keepsMarks(node: ElementNode): void {
  const checked = node.spec.props.checked[0]
  node.afterEvent = (event, [keys]) => {
    if (event === EVENTS.check && !sameKeys(node.props.get(checked), keys)) resendProp(node, checked)
  }
}

/** The same keys, in any order. */
function sameKeys(a: unknown, b: unknown): boolean {
  if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false
  const has = new Set(a)
  return b.every((key) => has.has(key))
}
