/**
 * Widgets (catalogue 4, protocol feature `widget.v1`): small surfaces a
 * worker declares next to its pages, which a host (the iii app's Home, the
 * ADE later) puts in a grid cell. The declaration (title, icon, sizes,
 * parameters) goes in `ready` and, through the build, in the worker's
 * descriptor, so the host lists widgets and draws their parameter form
 * without the VM. The view renders one `Widget` (its root, as `Page` is a
 * page's) and reads its size and parameters with `useWidget()`.
 */

import { type Accessor, type Component, createContext, useContext } from 'solid-js'
import { mountContext } from './context'
import { ICONS } from './generated/catalog'
import * as LIMITS from './generated/limits'
import { widgetSupport } from './runtime/widget-support'
import type { JsonObject, JsonValue } from './types'

// ── Declarations ────────────────────────────────────────────────────────────

/** A widget's cell: S 1×1, M 2×1, L 2×2, XL 4×2 (XL only with 4 columns or more). */
export type WidgetSize = 'S' | 'M' | 'L' | 'XL'

export const WIDGET_SIZES: readonly WidgetSize[] = ['S', 'M', 'L', 'XL']

/** The catalogue a widget's view needs at least (the `Widget` root). */
export const WIDGET_CATALOG = 4

/** Where a widget can stand: on the Dashboard, and beside a conversation, in its Context (catalogue 10). */
export type WidgetPlace = 'dashboard' | 'context'

export const WIDGET_PLACES: readonly WidgetPlace[] = ['dashboard', 'context']

/** The catalogue a widget of the Context needs at least. */
export const CONTEXT_CATALOG = 10

/** What a widget of the Context has to do with a conversation. */
export interface ContextOptions {
  /**
   * A function of this worker, called with `{ session_id }`. It answers null when the worker knows nothing of that
   * conversation, else `{ params, line, quiet?, pip? }` (catalog.json `context.answer`): `params` is what
   * `useWidget().known()` gives the view, `line` the widget in one line.
   */
  of: string
  /** A function of this worker that others observe: its event `{ session_id }` says that `of` may answer another thing now. */
  on?: string
  /** `of` may answer a `pip`, the few squares in the conversation's header while the Context is closed. */
  pip?: boolean
  /**
   * The functions of this worker the view calls by itself, which only read. Until the person touches the widget,
   * `iii.call` of any other is `forbidden`: it is there because somebody opened a conversation.
   */
  reads?: readonly string[]
}

export interface ParamOption {
  value: string
  label: string
  icon?: string
}

/** An option as written: its value (also its label), or `{value, label, icon?}`. */
export type ParamOptionInput = string | ParamOption

/** Shown only while another parameter equals this value (or, a `many`, contains it). */
export type ParamWhen = Readonly<Record<string, string | number | boolean>>

interface ParamCommon<V> {
  label: string
  default?: V
  when?: ParamWhen
  /**
   * Shown only while the widget is (or is being set) at one of these sizes:
   * some of the widget's own `sizes`, in S M L XL order (a `layout` that
   * only means something at L and XL). Hidden, it keeps its value.
   */
  sizes?: readonly WidgetSize[]
}

export interface OneParam extends ParamCommon<string> {
  kind: 'one'
  options: readonly ParamOptionInput[]
}

export interface ManyParam extends ParamCommon<readonly string[]> {
  kind: 'many'
  options: readonly ParamOptionInput[]
  min?: number
  /** At most this many: a number, or one per size (the view shows that many). */
  max?: number | Partial<Record<WidgetSize, number>>
}

export interface ToggleParam extends ParamCommon<boolean> {
  kind: 'toggle'
}

export interface TextParam extends ParamCommon<string> {
  kind: 'text'
  maxChars?: number
  placeholder?: string
}

export interface NumberParam extends ParamCommon<number> {
  kind: 'number'
  min?: number
  max?: number
  step?: number
  unit?: string
}

export interface FromParam<Multi extends boolean = boolean>
  extends ParamCommon<Multi extends true ? readonly string[] : string> {
  kind: 'from'
  /** A function of the worker's own namespace answering `{options: [{value, label, detail?}]}`. */
  fn: string
  multi?: Multi
}

export type ParamSpec =
  | OneParam
  | ManyParam
  | ToggleParam
  | TextParam
  | NumberParam
  | FromParam<true>
  | FromParam<false>

/** The value type of a parameter. */
export type ParamValue<P extends ParamSpec> = P extends OneParam
  ? string
  : P extends ManyParam
    ? readonly string[]
    : P extends ToggleParam
      ? boolean
      : P extends TextParam
        ? string
        : P extends NumberParam
          ? number
          : P extends FromParam<true>
            ? readonly string[]
            : string

export type ParamValues<P extends Record<string, ParamSpec>> = { readonly [K in keyof P]: ParamValue<P[K]> }

type Opts<P extends ParamSpec> = Omit<P, 'kind' | 'options' | 'fn'>

function fromParam(fn: string, o: Opts<FromParam<false>>): FromParam<false>
function fromParam(fn: string, o: Opts<FromParam<true>> & { multi: true }): FromParam<true>
function fromParam(fn: string, o: Opts<FromParam<false>> | Opts<FromParam<true>>): FromParam<boolean> {
  return { ...o, kind: 'from', fn } as FromParam<boolean>
}

/** The parameter kinds a widget declares (`params: { metrics: param.many(…) }`). */
export const param = {
  /** One of the options: a segmented control (up to 4) or a menu. */
  one: (options: readonly ParamOptionInput[], o: Opts<OneParam>): OneParam => ({ ...o, kind: 'one', options }),
  /** Several of the options, in the order the person puts them: a checklist. */
  many: (options: readonly ParamOptionInput[], o: Opts<ManyParam>): ManyParam => ({ ...o, kind: 'many', options }),
  /** On or off: a switch. */
  toggle: (o: Opts<ToggleParam>): ToggleParam => ({ ...o, kind: 'toggle' }),
  /** A short text: a field. */
  text: (o: Opts<TextParam>): TextParam => ({ ...o, kind: 'text' }),
  /** A number: a stepper or a field. */
  number: (o: Opts<NumberParam>): NumberParam => ({ ...o, kind: 'number' }),
  /**
   * Options the worker gives when the form opens: the host calls `fn` (a
   * function of the worker's own namespace) with `{}` and shows its
   * `{options: [{value, label, detail?}]}` in a menu, or a checklist with
   * `multi`.
   */
  from: fromParam,
}

export interface WidgetOptions<
  P extends Record<string, ParamSpec> = Record<string, ParamSpec>,
  K extends object = JsonObject,
> {
  /** 1 to 40 characters; the frame's title unless the view's `Widget` sets one. */
  title: string
  /** A Lucide icon name (one of the catalogue's `icons`). */
  icon: string
  /** Up to 120 characters, in the gallery. */
  blurb?: string
  /** Where it can stand (default: the Dashboard alone). */
  places?: readonly WidgetPlace[]
  /** With the place `context`: which conversations it is for, and what it knows of each. */
  context?: ContextOptions
  /** With the place `context`: the widget in words, for a screen reader and where the view can't be drawn. */
  text?: (known: K) => string
  /** The sizes the widget draws, any of S, M, L, XL. The Dashboard needs one; without that place there is none. */
  sizes?: readonly WidgetSize[]
  /** The size it is added at (default M when offered, else the first). */
  size?: WidgetSize
  /** At most `LIMITS.maxWidgetParams`, in the order the form shows them. */
  params?: P
  /** The view: renders one `Widget`, reads `useWidget()`. */
  view: Component
}

/** What `defineWidget` returns, for `defineApp({ widgets })`. */
export interface WidgetDefinition<
  P extends Record<string, ParamSpec> = Record<string, ParamSpec>,
  K extends object = JsonObject,
> extends WidgetOptions<P, K> {
  readonly __widget: true
}

/** Declares a widget; give it to `defineApp({ widgets: { <id>: … } })`. */
export function defineWidget<
  P extends Record<string, ParamSpec> = Record<string, never>,
  K extends object = JsonObject,
>(widget: WidgetOptions<P, K>): WidgetDefinition<P, K> {
  // The first widget brings in the code defineApp and the mount need for it
  // (runtime/widget-support), so a bundle without widgets carries none of it.
  widgetSupport.current ??= {
    declaration: widgetDeclaration,
    resolveParams,
    maxOf,
    readSurface,
    mountContext,
    context: WidgetContext,
  }
  return { ...widget, __widget: true }
}

// ── The declaration on the wire ─────────────────────────────────────────────

/** A parameter as `ready.widgets` and the descriptor carry it. */
export interface ParamDeclaration {
  key: string
  kind: ParamSpec['kind']
  label: string
  default: JsonValue
  when?: ParamWhen
  sizes?: WidgetSize[]
  options?: ParamOption[]
  min?: number
  max?: number | Partial<Record<WidgetSize, number>>
  maxChars?: number
  placeholder?: string
  step?: number
  unit?: string
  fn?: string
  multi?: boolean
}

/** A widget as `ready.widgets` and the descriptor carry it (catalog.json `widget.declaration`). */
export interface WidgetDeclaration {
  id: string
  title: string
  icon: string
  blurb: string
  /** Absent, as `size`, for one that has no place on the Dashboard: an app of an older catalogue leaves it out by that. */
  sizes?: WidgetSize[]
  size?: WidgetSize
  catalog: number
  params: ParamDeclaration[]
  /** Absent: the Dashboard alone. */
  places?: WidgetPlace[]
  context?: { of: string; on?: string; pip?: true; reads?: string[] }
}

const ID = /^[a-z][a-z0-9-]{0,31}$/
const ICON = /^[a-z0-9]+(-[a-z0-9]+)*$/
let knownIcons: Set<string> | undefined

function fail(where: string, message: string): never {
  throw new Error(`defineApp: widget ${where}: ${message}`)
}

function text(where: string, value: unknown, max: number, min = 1): string {
  if (typeof value !== 'string' || value.trim().length < min || value.length > max) {
    fail(where, `must be a string of ${min} to ${max} characters`)
  }
  return value
}

function options(where: string, given: unknown): ParamOption[] {
  if (!Array.isArray(given) || given.length === 0 || given.length > LIMITS.maxWidgetParamOptions) {
    fail(where, `options: 1 to ${LIMITS.maxWidgetParamOptions}`)
  }
  const seen = new Set<string>()
  return given.map((o, i) => {
    const opt: ParamOption = typeof o === 'string' ? { value: o, label: o } : { ...(o as ParamOption) }
    if (typeof opt.value !== 'string' || !opt.value) fail(where, `option ${i} has no value`)
    if (seen.has(opt.value)) fail(where, `option "${opt.value}" appears twice`)
    seen.add(opt.value)
    text(`${where} option "${opt.value}" label`, opt.label, 40)
    if (opt.icon !== undefined && !ICON.test(opt.icon))
      fail(where, `option "${opt.value}" icon is not a kebab-case name`)
    return opt.icon === undefined ? { value: opt.value, label: opt.label } : opt
  })
}

function finite(where: string, value: unknown): number | undefined {
  if (value === undefined) return undefined
  if (typeof value !== 'number' || !Number.isFinite(value)) fail(where, 'must be a finite number')
  return value
}

function count(where: string, value: unknown): number | undefined {
  if (value === undefined) return undefined
  if (!Number.isInteger(value) || (value as number) < 0) fail(where, 'must be a whole number, 0 or more')
  return value as number
}

declare const __IIIUI_NS__: string | undefined

function paramDeclaration(widget: string, key: string, p: ParamSpec): ParamDeclaration {
  const where = `"${widget}" param "${key}"`
  if (!ID.test(key)) fail(where, 'the key must match [a-z][a-z0-9-]{0,31}')
  const label = text(`${where} label`, p?.label, 40)
  const out: ParamDeclaration = { key, kind: p.kind, label, default: null }
  if (p.when !== undefined) {
    if (!p.when || typeof p.when !== 'object' || Array.isArray(p.when)) fail(where, 'when is {<key>: <value>}')
    out.when = { ...p.when }
  }
  if (p.sizes !== undefined) out.sizes = p.sizes as WidgetSize[]
  switch (p.kind) {
    case 'one': {
      out.options = options(where, p.options)
      const d = p.default ?? out.options[0].value
      if (!out.options.some((o) => o.value === d)) fail(where, `default "${d}" is not an option`)
      out.default = d
      break
    }
    case 'many': {
      out.options = options(where, p.options)
      const d = [...(p.default ?? [])]
      for (const v of d) if (!out.options.some((o) => o.value === v)) fail(where, `default "${v}" is not an option`)
      if (new Set(d).size !== d.length) fail(where, 'default repeats an option')
      out.default = d
      out.min = count(`${where} min`, p.min)
      if (typeof p.max === 'number') out.max = count(`${where} max`, p.max)
      else if (p.max !== undefined) {
        const max: Partial<Record<WidgetSize, number>> = {}
        for (const [size, n] of Object.entries(p.max)) {
          if (!WIDGET_SIZES.includes(size as WidgetSize)) fail(where, `max names an unknown size "${size}"`)
          max[size as WidgetSize] = count(`${where} max.${size}`, n)
        }
        out.max = max
      }
      break
    }
    case 'toggle':
      if (p.default !== undefined && typeof p.default !== 'boolean') fail(where, 'default must be true or false')
      out.default = p.default ?? false
      break
    case 'text': {
      const maxChars = count(`${where} maxChars`, p.maxChars) ?? LIMITS.maxWidgetTextChars
      if (maxChars < 1 || maxChars > LIMITS.maxWidgetTextChars)
        fail(where, `maxChars: 1 to ${LIMITS.maxWidgetTextChars}`)
      out.maxChars = maxChars
      const d = p.default ?? ''
      if (typeof d !== 'string' || d.length > maxChars)
        fail(where, `default must be a string of at most ${maxChars} characters`)
      out.default = d
      if (p.placeholder !== undefined) out.placeholder = text(`${where} placeholder`, p.placeholder, 80)
      break
    }
    case 'number': {
      out.min = finite(`${where} min`, p.min)
      out.max = finite(`${where} max`, p.max)
      out.step = finite(`${where} step`, p.step)
      if (p.unit !== undefined) out.unit = text(`${where} unit`, p.unit, 12)
      const d = finite(`${where} default`, p.default) ?? out.min ?? 0
      if ((out.min !== undefined && d < out.min) || (typeof out.max === 'number' && d > out.max)) {
        fail(where, 'default is out of min..max')
      }
      out.default = d
      break
    }
    case 'from': {
      if (typeof p.fn !== 'string' || !/^[^:\s]+::\S+$/.test(p.fn)) fail(where, 'fn must be a function id (<ns>::…)')
      const ns = typeof __IIIUI_NS__ === 'string' ? __IIIUI_NS__ : ''
      if (ns && !p.fn.startsWith(`${ns}::`)) fail(where, `fn must be a function of ${ns} (${ns}::…), not ${p.fn}`)
      out.fn = p.fn
      if (p.multi) out.multi = true
      const d = p.default ?? (p.multi ? [] : '')
      if (p.multi ? !Array.isArray(d) : typeof d !== 'string')
        fail(where, p.multi ? 'default must be a list' : 'default must be a string')
      out.default = (Array.isArray(d) ? [...d] : d) as JsonValue
      break
    }
    default:
      fail(where, `unknown kind "${(p as { kind?: unknown })?.kind}"`)
  }
  for (const k of Object.keys(out) as (keyof ParamDeclaration)[]) if (out[k] === undefined) delete out[k]
  return out
}

/** Checks one `defineApp` widget and turns it into its declaration (throws on anything invalid). */
export function widgetDeclaration(id: string, w: WidgetDefinition, appCatalog: number): WidgetDeclaration {
  if (!ID.test(id)) fail(`"${id}"`, 'the id must match [a-z][a-z0-9-]{0,31}')
  if (w?.__widget !== true) fail(`"${id}"`, 'is not a defineWidget(…) result')
  if (typeof w.view !== 'function') fail(`"${id}"`, 'has no view')
  const title = text(`"${id}" title`, w.title, 40)
  if (typeof w.icon !== 'string' || !ICON.test(w.icon)) fail(`"${id}" icon`, 'must be a kebab-case Lucide name')
  // <icon names> build.mjs takes this part out of a bundle whose icons it checks by itself.
  knownIcons ??= new Set<string>(ICONS)
  if (!knownIcons.has(w.icon))
    console.warn(
      `native-ui: widget "${id}" icon "${w.icon}" is not in the catalogue's icons; hosts draw a neutral square`,
    )
  // </icon names>
  const blurb = w.blurb === undefined ? '' : text(`"${id}" blurb`, w.blurb, 120, 0)
  const beside = contextDeclaration(id, w)
  const cell = beside?.places.includes('dashboard') === false ? noCell(id, w) : cellOf(id, w)
  const sizes = cell.sizes ?? []
  const entries = Object.entries(w.params ?? {})
  if (entries.length > LIMITS.maxWidgetParams) fail(`"${id}" params`, `at most ${LIMITS.maxWidgetParams}`)
  const params = entries.map(([key, p]) => paramDeclaration(id, key, p))
  const keys = new Set(params.map((p) => p.key))
  for (const p of params) {
    for (const [key, value] of Object.entries(p.when ?? {})) {
      if (key === p.key || !keys.has(key))
        fail(`"${id}" param "${p.key}" when`, `names "${key}", not another parameter`)
      if (!['string', 'number', 'boolean'].includes(typeof value))
        fail(`"${id}" param "${p.key}" when`, 'values are strings, numbers or booleans')
    }
    if (p.sizes) p.sizes = paramSizes(`"${id}" param "${p.key}" sizes`, p.sizes, sizes)
  }
  const looped = params.find((p) => whenLoops(params, p.key))
  if (looped) fail(`"${id}" param "${looped.key}" when`, 'leads back to this parameter (a loop)')
  const catalog = Math.max(appCatalog, beside ? CONTEXT_CATALOG : WIDGET_CATALOG)
  return { id, title, icon: w.icon, blurb, ...cell, catalog, params, ...beside }
}

/** The sizes of a widget of the Dashboard, and the one it is added at. */
function cellOf(id: string, w: WidgetDefinition): { sizes: WidgetSize[]; size: WidgetSize } {
  const given = w.sizes
  if (!Array.isArray(given) || given.length === 0) fail(`"${id}" sizes`, 'need at least one of S, M, L, XL')
  for (const s of given) if (!WIDGET_SIZES.includes(s)) fail(`"${id}" sizes`, `unknown size "${s}"`)
  const sizes = WIDGET_SIZES.filter((s) => given.includes(s))
  if (sizes.length !== given.length) fail(`"${id}" sizes`, 'repeat a size')
  const size = w.size ?? (sizes.includes('M') ? 'M' : sizes[0])
  if (!sizes.includes(size)) fail(`"${id}" size`, `"${size}" is not one of its sizes`)
  return { sizes, size }
}

/** A widget that has no place on the Dashboard says nothing that only a cell or its form has. */
function noCell(id: string, w: WidgetDefinition): { sizes?: undefined; size?: undefined } {
  for (const key of ['sizes', 'size', 'params'] as const) {
    if (w[key] !== undefined) fail(`"${id}" ${key}`, "is for the Dashboard, which isn't one of its places")
  }
  return {}
}

/** Where it stands and what it asks about a conversation; nothing for one of the Dashboard alone. */
function contextDeclaration(
  id: string,
  w: WidgetDefinition,
): Required<Pick<WidgetDeclaration, 'places' | 'context'>> | undefined {
  const where = `"${id}"`
  const given: readonly WidgetPlace[] = w.places ?? ['dashboard']
  if (!Array.isArray(given) || given.length === 0) fail(`${where} places`, 'need dashboard, context or both')
  for (const p of given) if (!WIDGET_PLACES.includes(p)) fail(`${where} places`, `unknown place "${p}"`)
  const places = WIDGET_PLACES.filter((p) => given.includes(p))
  if (places.length !== given.length) fail(`${where} places`, 'repeat a place')
  if (!places.includes('context')) {
    for (const key of ['context', 'text'] as const) {
      if (w[key] !== undefined) fail(`${where} ${key}`, "is for the Context, which isn't one of its places")
    }
    return undefined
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
  return {
    places,
    context: {
      of: own('of', c.of),
      ...(c.on === undefined ? {} : { on: own('on', c.on) }),
      ...(c.pip ? { pip: true as const } : {}),
      ...(reads.length ? { reads: reads.map((fn) => own('reads', fn)) } : {}),
    },
  }
}

/** A parameter's `sizes`: some of the widget's sizes, in S M L XL order, each once. */
function paramSizes(where: string, given: unknown, offered: readonly WidgetSize[]): WidgetSize[] {
  if (!Array.isArray(given) || given.length === 0)
    fail(where, `must be a non-empty list of the widget's sizes (${offered.join(' ')})`)
  const seen = new Set<string>()
  for (const s of given) {
    if (!offered.includes(s))
      fail(where, `${JSON.stringify(s)} is not one of the widget's sizes (${offered.join(' ')})`)
    if (seen.has(s)) fail(where, `repeat "${s}"`)
    seen.add(s)
  }
  const ordered = WIDGET_SIZES.filter((s) => seen.has(s))
  if (ordered.some((s, i) => s !== given[i]))
    fail(where, `must be in S M L XL order: ${ordered.join(' ')}, not ${given.join(' ')}`)
  return ordered
}

/** Whether following `when` from parameter `key` comes back to it. */
function whenLoops(params: readonly ParamDeclaration[], key: string): boolean {
  const byKey = new Map(params.map((p) => [p.key, p]))
  const seen = new Set<string>()
  const next = [...Object.keys(byKey.get(key)?.when ?? {})]
  while (next.length) {
    const k = next.pop() as string
    if (k === key) return true
    if (seen.has(k)) continue
    seen.add(k)
    next.push(...Object.keys(byKey.get(k)?.when ?? {}))
  }
  return false
}

// ── Values ──────────────────────────────────────────────────────────────────

function sameKind(p: ParamDeclaration, value: unknown): boolean {
  switch (p.kind) {
    case 'one':
      return typeof value === 'string' && !!p.options?.some((o) => o.value === value)
    case 'many':
      return Array.isArray(value) && value.every((v) => typeof v === 'string')
    case 'toggle':
      return typeof value === 'boolean'
    case 'text':
      return typeof value === 'string' && value.length <= (p.maxChars ?? LIMITS.maxWidgetTextChars)
    case 'number':
      return typeof value === 'number' && Number.isFinite(value)
    case 'from':
      return p.multi ? Array.isArray(value) && value.every((v) => typeof v === 'string') : typeof value === 'string'
  }
}

/**
 * The parameters a widget runs with: each declared key, from `given` when
 * its value fits the kind (a `many` keeps its known options, in order, once
 * each), else the default. Keys it does not declare are dropped.
 */
export function resolveParams(decl: WidgetDeclaration, given: unknown): JsonObject {
  const src = given && typeof given === 'object' && !Array.isArray(given) ? (given as JsonObject) : {}
  const out: JsonObject = {}
  for (const p of decl.params) {
    let value: JsonValue = p.default
    const v = src[p.key]
    if (v !== undefined && sameKind(p, v)) {
      if (p.kind === 'many') {
        const known = new Set(p.options?.map((o) => o.value))
        value = [...new Set(v as string[])].filter((x) => known.has(x))
      } else if (p.kind === 'number') {
        const n = v as number
        value = Math.min(typeof p.max === 'number' ? p.max : n, Math.max(p.min ?? n, n))
      } else value = v
    }
    out[p.key] = value
  }
  return out
}

/** The per-size limit of a `many` parameter at `size` (the options' count when it has none). */
export function maxOf(decl: WidgetDeclaration, key: string, size: WidgetSize): number {
  const p = decl.params.find((x) => x.key === key)
  if (!p) return 0
  const all = p.options?.length ?? Number.POSITIVE_INFINITY
  if (typeof p.max === 'number') return p.max
  if (p.max && typeof p.max === 'object') {
    // An unlisted size takes the next smaller size's limit, else the options' count.
    for (let i = WIDGET_SIZES.indexOf(size); i >= 0; i--) {
      const n = p.max[WIDGET_SIZES[i]]
      if (n !== undefined) return n
    }
  }
  return all
}

/** The surface a host mounts a widget in (`mount`'s fifth field, `surface` messages). */
export interface WidgetSurface {
  size: WidgetSize
  /** The body's box under the header, in dp. */
  w: number
  h: number
}

export function readSurface(value: unknown, fallback: WidgetSize): WidgetSurface {
  const s = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>
  const size = WIDGET_SIZES.includes(s.size as WidgetSize) ? (s.size as WidgetSize) : fallback
  const dim = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) && x >= 0 ? Math.min(x, 10_000) : 0)
  return { size, w: dim(s.w), h: dim(s.h) }
}

// ── useWidget ───────────────────────────────────────────────────────────────

/** A mounted widget, as `useWidget()` gives it to the view. */
export interface WidgetHandle<
  P extends Record<string, ParamSpec> = Record<string, ParamSpec>,
  K extends object = JsonObject,
> {
  /** The host's instance id of this widget. */
  readonly inst: number
  /** The declared widget id. */
  readonly widget: string
  /** Where this one stands. */
  readonly place: WidgetPlace
  /** The conversation, in the Context. */
  readonly session?: string
  /** In the Context: the `params` of what `context.of` answered for the conversation; change in place. `{}` elsewhere. */
  known: Accessor<K>
  /** The cell's size; changes in place (no remount). In the Context, which has no cells, L. */
  size: Accessor<WidgetSize>
  /** The body's box in dp; changes in place. */
  box: Accessor<{ w: number; h: number }>
  /** The parameters (each declared key, defaults filled in); change in place when the form saves. */
  params: Accessor<ParamValues<P>>
  /** How many of a `many` parameter the view shows at the current size. */
  max(key: keyof P & string): number
}

export const WidgetContext = /* @__PURE__ */ createContext<WidgetHandle>()

/** Where the widget being drawn stands, and how wide its body is; nothing outside one. */
export function useWidgetSurface(): { place: WidgetPlace; width: Accessor<number>; session?: string } | undefined {
  const handle = useContext(WidgetContext)
  if (!handle) return undefined
  const { place, session } = handle
  return { place, width: () => handle.box().w, ...(session === undefined ? {} : { session }) }
}

/** The widget being rendered: its size, box and parameters, as signals. */
export function useWidget<W extends WidgetDefinition<any, any> = WidgetDefinition>(): W extends WidgetDefinition<
  infer P,
  infer K
>
  ? WidgetHandle<P, K>
  : WidgetHandle {
  const handle = useContext(WidgetContext)
  if (!handle) throw new Error('useWidget is only available inside a widget view')
  return handle as never
}
