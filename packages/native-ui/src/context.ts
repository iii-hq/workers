/**
 * A widget in the Context of a conversation (catalogue 10, `context` in
 * catalog.json): what a worker knows about the conversation, beside it. The
 * host asks the worker (`context.of`) and gives its answer here; the view
 * reads it with `useWidget().known()`. Installed with the widgets' own code,
 * by the first `defineWidget`.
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
import type { Instance } from './app'
import { Widget } from './components'
import * as LIMITS from './generated/limits'
import { ElementNode, setNamedProp, setPageRoot, warnOnce } from './runtime/tree'
import { isVmStop, reportError } from './runtime/wire'
import type { JsonObject } from './types'
import {
  resolveParams,
  WidgetContext,
  type WidgetDeclaration,
  type WidgetDefinition,
  type WidgetHandle,
} from './widget'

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
export function mountContext(
  inst: number,
  { def, decl }: { def: WidgetDefinition<any, any>; decl: WidgetDeclaration },
  given: unknown,
  surface: unknown,
): Instance {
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
