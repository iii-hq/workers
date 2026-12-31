/**
 * A widget in the Context of a conversation (catalogue 10, `context` in
 * catalog.json): what a worker knows about the conversation, beside it. The
 * host asks the worker (`context.of`) and gives its answer here; the view
 * reads it with `useWidget().known()`. Installed with the widgets' own code,
 * by the first `defineWidget`; in the bundle of a worker that has none in the
 * Context, build.mjs puts `no-context.ts` in its place.
 */

import {
  batch,
  catchError,
  createComponent,
  createMemo,
  createRenderEffect,
  createRoot,
  createSignal,
  type JSX,
} from 'solid-js'
import { Widget } from './components'
import * as LIMITS from './generated/limits'
import { type Mount, mounts } from './runtime/message-support'
import { ElementNode, setNamedProp, setPageRoot, warnOnce } from './runtime/tree'
import { isVmStop, reportError } from './runtime/wire'
import type { JsonObject } from './types'
import {
  fail,
  resolveParams,
  WidgetContext,
  type WidgetDeclaration,
  type WidgetDefinition,
  type WidgetHandle,
  type WidgetPlace,
} from './widget'

declare const __IIIUI_NS__: string | undefined

const PLACES: readonly WidgetPlace[] = ['dashboard', 'context']

/** The catalogue a widget of the Context needs at least. */
const CONTEXT_CATALOG = 10

/**
 * What a widget says of the Context: where it stands and what it asks about a conversation, and with no place on the
 * Dashboard an empty `cell`. Nothing for one of the Dashboard alone.
 */
export function contextDeclaration(
  id: string,
  w: WidgetDefinition,
  appCatalog: number,
):
  | {
      cell?: { sizes?: undefined; size?: undefined }
      said: Required<Pick<WidgetDeclaration, 'places' | 'context' | 'catalog'>>
    }
  | undefined {
  const where = `"${id}"`
  const given: readonly WidgetPlace[] = w.places ?? ['dashboard']
  if (!Array.isArray(given) || given.length === 0) fail(`${where} places`, 'need dashboard, context or both')
  for (const p of given) if (!PLACES.includes(p)) fail(`${where} places`, `unknown place "${p}"`)
  const places = PLACES.filter((p) => given.includes(p))
  if (places.length !== given.length) fail(`${where} places`, 'repeat a place')
  if (!places.includes('context')) {
    for (const key of ['context', 'text'] as const) {
      if (w[key] !== undefined) fail(`${where} ${key}`, "is for the Context, which isn't one of its places")
    }
    return undefined
  }
  const cell = places.includes('dashboard') ? undefined : {}
  if (cell) {
    // Nothing that only a cell or its form has.
    for (const key of ['sizes', 'size', 'params'] as const) {
      if (w[key] !== undefined) fail(`${where} ${key}`, "is for the Dashboard, which isn't one of its places")
    }
  }
  const c = w.context
  if (!c || typeof c !== 'object') fail(`${where} context`, 'must say of: the function that knows a conversation')
  if (typeof w.text !== 'function') fail(where, 'has no text, which one of the Context needs')
  const own = (key: string, fn: unknown): string => {
    if (typeof fn !== 'string' || !/^[^:\s]+::\S+$/.test(fn))
      fail(`${where} context.${key}`, `${JSON.stringify(fn)} is not a function id (<ns>::…)`)
    const ns = typeof __IIIUI_NS__ === 'string' ? __IIIUI_NS__ : ''
    if (ns && !fn.startsWith(`${ns}::`)) fail(`${where} context.${key}`, `must be of ${ns} (${ns}::…), not ${fn}`)
    return fn
  }
  if (c.pip !== undefined && typeof c.pip !== 'boolean') fail(`${where} context.pip`, 'must be true or false')
  const reads = c.reads ?? []
  if (!Array.isArray(reads) || reads.length > LIMITS.maxMessageFunctions)
    fail(`${where} context.reads`, `at most ${LIMITS.maxMessageFunctions} functions`)
  mounts.context = mount
  return {
    cell,
    said: {
      catalog: Math.max(appCatalog, CONTEXT_CATALOG),
      places,
      context: {
        of: own('of', c.of),
        ...(c.on === undefined ? {} : { on: own('on', c.on) }),
        ...(c.pip ? { pip: true as const } : {}),
        ...(reads.length ? { reads: reads.map((fn) => own('reads', fn)) } : {}),
      },
    },
  }
}

const object = (value: unknown): JsonObject =>
  value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as JsonObject) : {}

const dim = (value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 ? Math.min(value, 10_000) : 0

/** The `Widget` a view gives, whatever wraps it. */
function widgetOf(value: unknown): ElementNode | null {
  while (typeof value === 'function') value = value()
  if (Array.isArray(value)) return value.map(widgetOf).find((n) => n !== null) ?? null
  if (!(value instanceof ElementNode)) return null
  if (value.typeName === 'Widget') return value
  warnOnce('a widget view renders a Widget as its root')
  return null
}

/**
 * Mounts one. What fails in it leaves its words, and never takes the
 * worker's other surfaces with it: only a VM that stopped is fatal.
 */
const mount: Mount = (inst, id, given, surface, widget) => {
  if (!widget?.decl.context) {
    reportError(new Error(`the host mounted widget "${id}" in the Context, where defineApp didn't put it`))
    return undefined
  }
  const { def, decl } = widget
  return createRoot((dispose) => {
    const boxOf = (value: unknown) => ({ w: dim(object(value).w), h: dim(object(value).h) })
    const [box, setBox] = createSignal(boxOf(surface), { equals: (a, b) => a.w === b.w && a.h === b.h })
    const [known, setKnown] = createSignal(object(object(given).known), {
      equals: (a, b) => JSON.stringify(a) === JSON.stringify(b),
    })
    // The view failed: its words stand for it until there is something new to draw.
    const [failed, setFailed] = createSignal(false)
    const wrong = (err: unknown) => {
      if (isVmStop(err)) throw err
      reportError(err)
    }
    const words = createMemo(() => {
      try {
        const said = def.text?.(known())
        if (typeof said !== 'string' || !said.trim()) throw new Error(`widget "${decl.id}": text must answer words`)
        return said.slice(0, LIMITS.maxMessageTextChars)
      } catch (err) {
        wrong(err)
        return null
      }
    })
    const params = resolveParams(decl, {})
    const session = object(surface).session
    const handle: WidgetHandle = {
      inst,
      widget: decl.id,
      place: 'context',
      session: typeof session === 'string' ? session : '',
      known,
      size: () => 'L',
      box,
      params: () => params as never,
      max: () => 0,
    }
    const view = () =>
      catchError(
        () =>
          createComponent(WidgetContext.Provider, {
            value: handle,
            get children() {
              return createComponent(def.view, {})
            },
          }),
        (err) => {
          wrong(err)
          setFailed(true)
        },
      )
    const drawn = createMemo(() => (failed() ? null : view()))
    const bare = () => createComponent(Widget, {}) as JSX.Element
    createRenderEffect(() => {
      const root = widgetOf(drawn()) ?? widgetOf(bare())
      if (root) setNamedProp(root, 'text', words())
      setPageRoot(inst, root)
    })
    return {
      dispose,
      ref: Object.freeze({ inst, name: decl.id, params: Object.freeze({}) }),
      widget: {
        surface: (value) => setBox(boxOf(value)),
        // A view that failed is tried again with what is known now, not with what it failed on.
        params: (value) =>
          batch(() => {
            setKnown(object(object(value).known))
            setFailed(false)
          }),
      },
    }
  })
}
