/**
 * The app: the page table `defineApp` declares (sent in `ready`), page
 * instances the host mounts and unmounts, and the events the host sends to
 * nodes (design §5.3, §5.6, §10.2, §10.4). Widgets (catalogue 4, `widget.v1`)
 * and messages (catalogue 10) are declared here too and mount as instances
 * with a surface.
 */

import {
  batch,
  catchError,
  createComponent,
  createContext,
  createRenderEffect,
  createRoot,
  createSignal,
  type JSX,
} from 'solid-js'
import { CATALOG_VERSION, COMMON_PROPS, FEATURES, IN, OP, ROOT_PAGE } from './generated/catalog'
import { EVENTS } from './generated/events'
import * as LIMITS from './generated/limits'
import type { MessageDefinition } from './message'
import { messageSupport, mounts } from './runtime/message-support'
import {
  appCatalog,
  clearPage,
  ElementNode,
  hasPageRoot,
  isBinding,
  nodeById,
  ownerOf,
  type SlotNode,
  setPageRoot,
  warnOnce,
} from './runtime/tree'
import { widgetSupport } from './runtime/widget-support'
import { isVmStop, onEntry, onFlush, push, reportError, run } from './runtime/wire'
import type { JsonObject } from './types'
import { SDK_VERSION } from './version'
import type { WidgetDeclaration, WidgetDefinition, WidgetHandle } from './widget'

/** A mounted page instance. */
export interface PageRef {
  readonly inst: number
  readonly name: string
  readonly params: Readonly<JsonObject>
}

export type PageComponent = (props: { page: PageRef; params: JsonObject }) => JSX.Element

export interface PageOptions {
  component: PageComponent
  /** A modal card: the host draws an X instead of the chevron and hides the app toolbar. */
  modal?: boolean
  /** The card takes the whole height (the app toolbar hides). */
  fullScreen?: boolean
}

export interface AppDefinition {
  /**
   * The lowest catalogue version the app needs (default 1), sent in `ready`:
   * an iii app with an older catalogue shows "Needs a newer iii app" instead
   * of running it. Declare 2 to use `Markdown`, `Lanes`, `hue`, `dragGroup`
   * or `listFill` (the SDK warns when a newer type or prop is used without
   * it), and give the worker's descriptor the same (`NativeUi::catalog(2)`).
   */
  catalog?: number
  /**
   * Catalogue 14: those before `catalog` that the app uses nothing of. An iii app may draw 14 before 13 is there
   * (`iii.env.draws`), and opens the app with `{ catalog: 14, without: [13] }`; one that draws neither shows "Needs a
   * newer iii app" as ever. Give the worker's descriptor the same (`NativeUi::without(&[13])`). The SDK warns when a
   * type or a prop of one of them is used.
   */
  without?: readonly number[]
  pages: Record<string, PageComponent | PageOptions>
  /**
   * The app's widgets (catalogue 4), by id (`[a-z][a-z0-9-]{0,31}`, at most
   * `LIMITS.maxWidgetsPerApp`): `defineWidget(…)` results. Their
   * declarations go in `ready`, and the build writes them next to the bundle
   * for the worker's descriptor (`NativeUi::widgets`).
   */
  widgets?: Record<string, WidgetDefinition<any, any>>
  /**
   * What the Chat draws where functions of this worker ran (catalogue 10):
   * `defineMessage(…)` results, at most `LIMITS.maxMessagesPerApp`. Their
   * declarations go in `ready`, and the build writes them next to the
   * bundle for the worker's descriptor (`NativeUi::messages`).
   */
  messages?: readonly MessageDefinition<any>[]
}

interface PageDef {
  component: PageComponent
  modal: boolean
  fullScreen: boolean
}

/** The pages `defineApp` declared, by name. */
export const declaredPages = new Map<string, PageDef>()

export const PageContext = createContext<PageRef>()

/** The widgets `defineApp` declared, by id: the definition and its wire declaration. */
export const declaredWidgets = new Map<string, { def: WidgetDefinition; decl: WidgetDeclaration }>()

/**
 * Declares the app's pages and tells the host the bundle is ready. Call it
 * once, at the top level of the bundle; `root` is required.
 */
export function defineApp(app: AppDefinition): void {
  if (declaredPages.size) throw new Error('defineApp was already called')
  const catalog = app?.catalog ?? 1
  if (!Number.isInteger(catalog) || catalog < 1 || catalog > CATALOG_VERSION) {
    throw new Error(`defineApp: catalog is a version from 1 to ${CATALOG_VERSION} (this SDK's), got ${catalog}`)
  }
  const without = app.without ?? []
  if (!without.every((n) => Number.isInteger(n) && n > 1 && n < catalog)) {
    throw new Error(`defineApp: without [${without}]: only catalogues from 2 to ${catalog - 1}`)
  }
  const entries = Object.entries(app?.pages ?? {})
  if (!entries.some(([name]) => name === ROOT_PAGE)) throw new Error('defineApp: the pages need a "root" page')
  for (const [name, page] of entries) {
    const def = typeof page === 'function' ? { component: page } : page
    if (!name || typeof def?.component !== 'function') throw new Error(`defineApp: page "${name}" has no component`)
    declaredPages.set(name, { component: def.component, modal: !!def.modal, fullScreen: !!def.fullScreen })
  }
  const widgets = Object.entries(app?.widgets ?? {})
  if (widgets.length > LIMITS.maxWidgetsPerApp) {
    throw new Error(`defineApp: at most ${LIMITS.maxWidgetsPerApp} widgets, got ${widgets.length}`)
  }
  for (const [id, def] of widgets) {
    // Installed by defineWidget (runtime/widget-support): without it, this is not one of its results.
    const support = widgetSupport.current
    if (!support) throw new Error(`defineApp: widget "${id}": is not a defineWidget(…) result`)
    declaredWidgets.set(id, { def, decl: support.declaration(id, def, catalog) })
  }
  // Installed by defineMessage (runtime/message-support), as the widgets' is.
  const messages = messageSupport.current?.declare(app?.messages ?? [], catalog) ?? []
  if (app?.messages?.length && !messages.length)
    throw new Error('defineApp: message 0: is not a defineMessage(…) result')
  appCatalog.version = catalog
  appCatalog.without = without
  appCatalog.widgets = Math.max(
    0,
    ...[...declaredWidgets.values()].map((w) => w.decl.catalog),
    ...messages.map((m) => m.catalog),
  )
  push([
    OP.ready,
    {
      sdk: SDK_VERSION,
      catalog,
      features: [...FEATURES],
      pages: [...declaredPages].map(([name, d]) => ({ name, modal: d.modal, fullScreen: d.fullScreen })),
      ...(declaredWidgets.size ? { widgets: [...declaredWidgets.values()].map((w) => w.decl) } : {}),
      ...(messages.length ? { messages } : {}),
      ...(without.length ? { without } : {}),
    } as unknown as JsonObject,
  ])
}

interface Instance {
  dispose: () => void
  ref: PageRef
  /** A widget's in-place updates, or a message's (`surface`, `params`); absent for a page. */
  widget?: { surface(value: unknown): void; params(value: unknown): void }
}

export type { Instance }

const instances = new Map<number, Instance>()

/** The single node a page's component rendered (functions are read in a tracking scope). */
function rootNode(value: unknown): ElementNode | null {
  while (typeof value === 'function') value = value()
  if (Array.isArray(value)) {
    const nodes = value.map(rootNode).filter((n): n is ElementNode => n !== null)
    if (nodes.length > 1) warnOnce('a page renders one root node; the others are ignored')
    return nodes[0] ?? null
  }
  if (value instanceof ElementNode) return value
  if (value !== null && value !== undefined && typeof value !== 'boolean') warnOnce('a page must render a component')
  return null
}

function mount(inst: number, name: string, params: JsonObject): void {
  const def = declaredPages.get(name)
  if (!def) {
    reportError(new Error(`the host mounted page "${name}", which defineApp did not declare`))
    return
  }
  const ref: PageRef = Object.freeze({ inst, name, params: Object.freeze({ ...params }) })
  createRoot((dispose) => {
    instances.set(inst, { dispose, ref })
    catchError(
      () => {
        const content = createComponent(PageContext.Provider, {
          value: ref,
          get children() {
            return createComponent(def.component, { page: ref, params: ref.params as JsonObject })
          },
        })
        createRenderEffect(() => setPageRoot(inst, rootNode(content)))
      },
      // A page that never rendered is fatal (the failure screen with
      // Restart); a later error in one of its effects is not. Solid runs
      // this handler after the render, so the root tells which one it is.
      (err) => {
        if (isVmStop(err)) throw err
        reportError(err, { fatal: !hasPageRoot(inst) })
      },
    )
  })
}

/** A widget's view rendered a root other than `Widget`. */
function checkWidgetRoot(node: ElementNode | null): ElementNode | null {
  if (node && node.typeName !== 'Widget') warnOnce('a widget view renders a Widget as its root')
  return node
}

function mountWidget(inst: number, id: string, given: JsonObject, surfaceValue: unknown): void {
  const widget = declaredWidgets.get(id)
  if (!widget) {
    reportError(new Error(`the host mounted widget "${id}", which defineApp did not declare`))
    return
  }
  const { def, decl } = widget
  // Declared, so defineWidget installed the support.
  const { readSurface, resolveParams, maxOf, context } = widgetSupport.current as NonNullable<
    typeof widgetSupport.current
  >
  const first = readSurface(surfaceValue, decl.size ?? 'M')
  const [size, setSize] = createSignal(first.size)
  const [box, setBox] = createSignal({ w: first.w, h: first.h }, { equals: (a, b) => a.w === b.w && a.h === b.h })
  const [params, setParams] = createSignal(resolveParams(decl, given))
  const ref: PageRef = Object.freeze({ inst, name: id, params: Object.freeze({ ...params() }) })
  const handle: WidgetHandle = {
    inst,
    widget: id,
    place: 'dashboard',
    known: () => ({}),
    size,
    box,
    params: params as unknown as WidgetHandle['params'],
    max: (key) => maxOf(decl, key, size()),
  }
  createRoot((dispose) => {
    instances.set(inst, {
      dispose,
      ref,
      widget: {
        surface: (value) => {
          const next = readSurface(value, size())
          batch(() => {
            setSize(next.size)
            setBox({ w: next.w, h: next.h })
          })
        },
        params: (value) => setParams(resolveParams(decl, value)),
      },
    })
    catchError(
      () => {
        const content = createComponent(context.Provider, {
          value: handle,
          get children() {
            return createComponent(def.view, {})
          },
        })
        createRenderEffect(() => setPageRoot(inst, checkWidgetRoot(rootNode(content))))
      },
      (err) => {
        if (isVmStop(err)) throw err
        reportError(err, { fatal: !hasPageRoot(inst) })
      },
    )
  })
}

function unmount(inst: number): void {
  const instance = instances.get(inst)
  if (!instance) return
  instances.delete(inst)
  instance.dispose()
  clearPage(inst)
}

onEntry(IN.mount, ([, page, name, params, surface]) => {
  const given = (params && typeof params === 'object' ? params : {}) as JsonObject
  const kind = surface && typeof surface === 'object' ? (surface as JsonObject).kind : undefined
  const id = String(name)
  unmount(page as number)
  if (kind === 'widget') mountWidget(page as number, id, given, surface)
  else if (kind === 'message' || kind === 'context') {
    const mounted = mounts[kind]?.(page as number, id, given, surface, declaredWidgets.get(id))
    if (mounted) instances.set(page as number, mounted)
  } else mount(page as number, id, given)
})

onEntry(IN.surface, ([, page, surface]) => instances.get(page as number)?.widget?.surface(surface))

onEntry(IN.params, ([, page, params]) => instances.get(page as number)?.widget?.params(params))

onEntry(IN.unmount, ([, page]) => unmount(page as number))

type Handler = (...args: any[]) => void

/** The row of a List an event is of. */
interface Row {
  list: ElementNode
  key: unknown
}

/** The buttons held now (media.hold): the same one of a template can be held in two rows. */
let holds: { node: ElementNode; handler: Handler; row?: Row; item: unknown[] }[] = []

/** What the handlers of `row` get first: its item, as it is now. */
const itemOf = (row?: Row): unknown[] => (row ? [row.list.list?.get(row.key)] : [])

/** Whether the host draws `node`: neither it nor what holds it is hidden and, in a List, its row is there and of its template. */
function drawn(node: ElementNode, row?: Row): boolean {
  const [item] = itemOf(row) as any[]
  if (!node.live || (row && item === undefined)) return false
  for (let n = node; ; ) {
    let visible = n.props.get(COMMON_PROPS.visible[0])
    if (isBinding(visible)) visible = visible.$item.split('.').reduce((value, key) => value?.[key], item)
    if (visible === false) return false
    const up = n.parent
    if (!up) return true
    n = ownerOf(up)
    if (n === row?.list) {
      const kind = n.props.get(n.spec.props.kindField[0]) as string
      if ((up as SlotNode).slot !== 1 + Number((kind && item[kind]) || 0)) return false
    }
  }
}

/** Runs the handler of an event of `node`; the item comes first when it is of a List's row. */
function tell(node: ElementNode, event: unknown, args: unknown[], row?: Row): void {
  const handler = node.handlers?.get(event as number)
  if (!handler) return
  const item = itemOf(row)
  if (event === EVENTS.hold) {
    const [phase] = args
    const others = holds.filter((h) => h.node !== node || h.row?.key !== row?.key)
    // The touch goes on after the end that the SDK said by itself, below.
    if (phase !== 'start' && others.length === holds.length) return
    holds = others
    if (phase !== 'release' && phase !== 'cancel') holds.push({ node, handler, row, item })
  }
  run(() => handler(...item, ...args))
}

// Every start of a hold has an end: no touch says it when the button is not there any more, or doesn't listen.
onFlush(() => {
  holds = holds.filter(({ node, handler, row, item }) => {
    const now = node.handlers?.get(EVENTS.hold)
    if (now && drawn(node, row)) return true
    const [last] = itemOf(row)
    // After this batch: what the script does with it goes in the next one.
    queueMicrotask(() => run(() => (now ?? handler)(...(last === undefined ? item : [last]), 'cancel')))
    return false
  })
})

onEntry(IN.event, ([, id, event, args]) => {
  const node = nodeById(id)
  if (!node) return // destroyed meanwhile (design §5.6)
  const list = Array.isArray(args) ? args : []
  tell(node, event, list)
  node.afterEvent?.(event as number, list)
})

onEntry(IN.itemEvent, ([, listId, key, id, event, args]) => {
  const list = nodeById(listId)
  const node = nodeById(id)
  if (!list || !node || list.list?.get(key) === undefined) return
  tell(node, event, Array.isArray(args) ? args : [], { list, key })
})

onEntry(IN.text, ([, id, count, text]) => {
  const node = nodeById(id)
  if (node?.onText) run(() => node.onText?.(count as number, String(text ?? '')))
})
