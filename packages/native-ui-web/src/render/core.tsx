/**
 * The renderer's plumbing: the host and item contexts, one node's
 * subscription, prop reads (bindings resolved, defaults applied, enums as
 * names), the common props (design §6.1) as CSS, presses and long presses,
 * the colour tokens and the icon.
 */

import {
  type CSSProperties,
  createContext,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { catalog, isBinding, type Json, propByName } from '../host/catalog'
import type { WebHost } from '../host/host'
import { type HostNode, itemPath, type JsonObjectItem } from '../host/tree'
import { ICONS } from './icons.generated'

// ── Contexts ─────────────────────────────────────────────────────────────────

export const HostContext = createContext<WebHost | null>(null)

export function useHost(): WebHost {
  const host = useContext(HostContext)
  if (!host) throw new Error('native-ui-web: a node outside its host')
  return host
}

/** The List row being drawn: template nodes read `$item` bindings from it and send item events. */
export interface ItemScope {
  listId: number
  key: Json
  item: JsonObjectItem
}

export const ItemContext = createContext<ItemScope | null>(null)

/** How the parent lays its children out: what `weight`, `width: -1` and `height: -1` mean for a child. */
export type ParentKind = 'column' | 'row' | 'box' | 'scrollV' | 'scrollH' | 'none'

export const ParentContext = createContext<ParentKind>('none')

/** The page card being drawn (design §6.6): what its chevron does, whether it is modal. */
export interface PageFrame {
  inst: number
  onBack: (() => void) | null
  modal: boolean
  /** A `Page` here is a page (a card's root, a ListDetail's detail); elsewhere it draws its body. */
  place: boolean
}

export const PageFrameContext = createContext<PageFrame | null>(null)

/** The window is wide (≥ 720 px, `env.windowClass`). */
export const WideContext = createContext(false)

/** Where overlays (a Sheet, a menu) go: the preview's frame. */
export const OverlayContext = createContext<HTMLElement | null>(null)

/** The page card being drawn (its `section`): a compact ListDetail's detail covers it. */
export const CardElementContext = createContext<HTMLElement | null>(null)

/** The page card being drawn is the top one (its focus requests and sheets apply). */
export const TopCardContext = createContext(true)

/** Inside a vertical scroller (a Scroll's, a List's or a Sheet's content): a List there is drawn whole. */
export const InVerticalScrollContext = createContext(false)

/** The widget being drawn in a cell (widget.v1): what its Widget root shows when the view leaves it out, and its tap. */
export interface WidgetFrame {
  /** The declaration's title and icon. */
  title: string
  icon: string
  size: string
  /** A tap: open this page with these params (null: the widget is not tappable here). */
  onOpen: ((page: string, params: Record<string, Json>) => void) | null
}

export const WidgetFrameContext = createContext<WidgetFrame | null>(null)

/** Inside a Widget's body: nothing scrolls (a Scroll is a plain column, cut; a List with fit draws what fits). */
export const InWidgetContext = createContext(false)

// ── One node ─────────────────────────────────────────────────────────────────

/** The node `id`, re-rendering whenever it changes; null once destroyed. */
export function useNode(id: number): HostNode | null {
  const host = useHost()
  const subscribe = useCallback((cb: () => void) => host.subscribeNode(id, cb), [host, id])
  useSyncExternalStore(
    subscribe,
    () => host.tree.nodes.get(id)?.version ?? -1,
    () => host.tree.nodes.get(id)?.version ?? -1,
  )
  return host.tree.nodes.get(id) ?? null
}

/** A prop as the host reads it: a binding resolved against the row's item, null as the default, an enum as its name. */
export function read(node: HostNode, name: string, item: JsonObjectItem | null | undefined): Json {
  const spec = propByName(node.type, name)
  if (!spec) return null
  let v: Json | undefined = node.props.get(spec.tag)
  if (isBinding(v)) v = item ? itemPath(item, v.$item) : undefined
  if (v === undefined || v === null) v = spec.default
  if (spec.type === 'enum') {
    const names = catalog.enums[spec.enum ?? ''] ?? []
    if (typeof v === 'number' && Number.isInteger(v) && v >= 0 && v < names.length) return names[v]
    return typeof spec.default === 'number' ? (names[spec.default] ?? null) : null
  }
  return v === undefined ? null : v
}

/** Typed reads of one node's props, for the row being drawn. */
export interface Props {
  node: HostNode
  item: JsonObjectItem | null
  raw(name: string): Json
  str(name: string): string | null
  text(name: string): string
  num(name: string): number | null
  bool(name: string): boolean
  /** An enum prop's name (`role` → `'title'`), or null where its default is null. */
  en(name: string): string | null
  strs(name: string): string[] | null
}

export function propsOf(node: HostNode, item: JsonObjectItem | null): Props {
  const raw = (name: string) => read(node, name, item)
  return {
    node,
    item,
    raw,
    str: (name) => {
      const v = raw(name)
      return typeof v === 'string' ? v : null
    },
    text: (name) => {
      const v = raw(name)
      return typeof v === 'string' ? v : v === null ? '' : String(v)
    },
    num: (name) => {
      const v = raw(name)
      return typeof v === 'number' && Number.isFinite(v) ? v : null
    },
    bool: (name) => raw(name) === true,
    en: (name) => {
      const v = raw(name)
      return typeof v === 'string' ? v : null
    },
    strs: (name) => {
      const v = raw(name)
      return Array.isArray(v) ? v.map((s) => (typeof s === 'string' ? s : String(s))) : null
    },
  }
}

/** Whether the node subscribed `event` (its `events` mask). */
export function subscribed(p: Props, event: string): boolean {
  const mask = p.num('events') ?? 0
  const tag = catalog.events.find((e) => e.name === event)?.tag
  return tag !== undefined && (mask & (1 << tag)) !== 0
}

/** Sends a node's event: a plain event, or in a template row an item event. */
export function useFire(): (node: HostNode, event: string, args?: Json[]) => void {
  const host = useHost()
  const scope = useContext(ItemContext)
  return useCallback(
    (node: HostNode, event: string, args: Json[] = []) => {
      if (scope) host.emitItem(scope.listId, scope.key, node.id, event, args)
      else host.emit(node.id, event, args)
    },
    [host, scope],
  )
}

// ── Common props ─────────────────────────────────────────────────────────────

const ALIGN: Record<string, CSSProperties['alignSelf']> = {
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  stretch: 'stretch',
}

/** CSS padding of a `padding` value: all sides, [vertical, horizontal] or [top, end, bottom, start]. */
export function paddingCss(v: Json): string | undefined {
  if (typeof v === 'number') return v ? `${v}px` : undefined
  if (Array.isArray(v) && v.length === 2) return `${v[0]}px ${v[1]}px`
  if (Array.isArray(v) && v.length === 4) return `${v[0]}px ${v[1]}px ${v[2]}px ${v[3]}px`
  return undefined
}

/** Whether a padding value is zero (the component's own default padding then applies). */
export function paddingIsZero(v: Json): boolean {
  if (typeof v === 'number') return v === 0
  if (Array.isArray(v)) return v.every((x) => x === 0)
  return true
}

export interface CommonAttrs {
  className: string
  style: CSSProperties
  'data-nui-id': number
  'data-testid'?: string
  'aria-label'?: string
}

/**
 * The common props of a node as the attributes of its outer element: weight, width, height (−1 fills),
 * alignSelf, padding, testTag (`data-testid`), a11yLabel (`aria-label`), plus the component's own class and
 * style. `visible: false` is handled by the caller (the node is not drawn).
 */
export function common(
  p: Props,
  parent: ParentKind,
  className: string,
  style?: CSSProperties,
  /** `padding`: inside the element (a container's, the default), `outside` it (a leaf control's), or not at all. */
  options: { padding?: boolean | 'outside' } = {},
): CommonAttrs {
  const s: CSSProperties = { ...style }
  const rowish = parent === 'row' || parent === 'scrollH'
  const colish = parent === 'column' || parent === 'scrollV'
  // Weights share a Column's or a Row's space; in a scroller there is none to share.
  const weight = parent === 'row' || parent === 'column' ? (p.num('weight') ?? 0) : 0
  if (weight > 0) {
    s.flex = `${weight} 1 0px`
    if (rowish) s.minWidth = 0
    else s.minHeight = 0
  }
  const width = p.num('width')
  if (width === -1) {
    if (rowish) {
      if (!(weight > 0)) s.flex = '1 1 0px'
      s.minWidth = 0
    } else if (colish) s.alignSelf = 'stretch'
    else s.width = '100%'
  } else if (width !== null && width >= 0) {
    s.width = `${width}px`
    if (rowish) s.flexShrink = 0
    s.maxWidth = '100%'
  }
  const height = p.num('height')
  if (height === -1) {
    if (parent === 'column') {
      if (!(weight > 0)) s.flex = '1 1 0px'
      s.minHeight = 0
    } else if (rowish) s.alignSelf = 'stretch'
    else if (parent !== 'scrollV') s.height = '100%'
  } else if (height !== null && height >= 0) {
    s.height = `${height}px`
    if (colish) s.flexShrink = 0
  }
  const alignSelf = p.en('alignSelf')
  if (alignSelf) s.alignSelf = ALIGN[alignSelf]
  if (options.padding !== false) {
    const pad = paddingCss(p.raw('padding'))
    if (pad && options.padding === 'outside') s.margin = pad
    else if (pad) s.padding = pad
  }
  const attrs: CommonAttrs = { className, style: s, 'data-nui-id': p.node.id }
  const testTag = p.str('testTag')
  if (testTag) attrs['data-testid'] = testTag
  const label = p.str('a11yLabel')
  if (label) attrs['aria-label'] = label
  return attrs
}

// ── Presses ──────────────────────────────────────────────────────────────────

const LONG_PRESS_MS = 500

export interface PressHandlers {
  onClick?: (e: MouseEvent) => void
  onContextMenu?: (e: MouseEvent) => void
  onPointerDown?: (e: PointerEvent) => void
  onPointerUp?: (e: PointerEvent) => void
  onPointerLeave?: (e: PointerEvent) => void
  onPointerCancel?: (e: PointerEvent) => void
  onKeyDown?: (e: KeyboardEvent) => void
  onKeyUp?: (e: KeyboardEvent) => void
  role?: string
  tabIndex?: number
}

/**
 * A tap and a long press (or a right click), each only when given: no long press is armed without
 * `onLongPress` (design §6.1). `role` and `tabIndex` make a non-button element a keyboard target.
 */
export function usePress(
  onPress: (() => void) | null,
  onLongPress: (() => void) | null,
  options: { enabled?: boolean; role?: string } = {},
): PressHandlers {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const fired = useRef(false)
  const enabled = options.enabled !== false
  if (!enabled || (!onPress && !onLongPress)) return {}
  const clear = () => {
    if (timer.current) clearTimeout(timer.current)
    timer.current = null
  }
  const out: PressHandlers = {
    onClick: (e) => {
      if (fired.current) {
        fired.current = false
        return
      }
      if (onPress) {
        e.stopPropagation()
        onPress()
      }
    },
  }
  if (onLongPress) {
    out.onPointerDown = (e) => {
      if (e.button !== 0) return
      fired.current = false
      clear()
      timer.current = setTimeout(() => {
        fired.current = true
        onLongPress()
      }, LONG_PRESS_MS)
    }
    out.onPointerUp = clear
    out.onPointerLeave = clear
    out.onPointerCancel = clear
    out.onContextMenu = (e) => {
      e.preventDefault()
      e.stopPropagation()
      clear()
      onLongPress()
    }
  }
  if (options.role) {
    out.role = options.role
    out.tabIndex = 0
    out.onKeyDown = (e) => {
      if ((e.key === 'Enter' || e.key === ' ') && onPress) {
        e.preventDefault()
        onPress()
      }
    }
  }
  return out
}

const HOLD_MS = 250
/** How far from the button letting go cancels, and how near it no longer does. */
const OUT = 96
const BACK = 72

/**
 * media.hold (catalogue 6): a button held 250 ms says `start` and stays pressed; the touch that did it is then no
 * press. `press` is what a shorter one does; with no `say` its handlers come back as they are.
 */
export function useHold(
  say: ((phase: 'start' | 'out' | 'back' | 'release' | 'cancel') => void) | null,
  press: PressHandlers,
  options: { enabled?: boolean } = {},
): { held: boolean; handlers: PressHandlers & { onPointerMove?: PressHandlers['onPointerUp']; onBlur?: () => void } } {
  const [held, setHeld] = useState(false)
  // `down`: pressed here, by a pointer or a key; `swallow`: the click to come is that of a touch that held.
  const s = useRef<{
    timer?: ReturnType<typeof setTimeout>
    down: boolean
    held: boolean
    out: boolean
    swallow: boolean
  }>({ down: false, held: false, out: false, swallow: false }).current
  const tell = useRef(say)
  tell.current = say
  // Turned off while it is held, it is held on.
  const live = say !== null && (options.enabled !== false || held)
  /** Lets go; false when it wasn't held. */
  const end = (phase: 'release' | 'cancel'): boolean => {
    clearTimeout(s.timer)
    s.down = false
    if (!s.held) return false
    s.held = false
    setHeld(false)
    tell.current?.(phase)
    // The click comes right after, if it does.
    setTimeout(() => {
      s.swallow = false
    }, 50)
    return true
  }
  const gone = useRef(end)
  gone.current = end
  useEffect(() => {
    if (live) return () => void gone.current('cancel')
  }, [live])
  if (!live) return { held: false, handlers: press }
  const begin = (then?: () => void) => {
    clearTimeout(s.timer)
    Object.assign(s, { down: true, swallow: false })
    s.timer = setTimeout(() => {
      Object.assign(s, { held: true, out: false, swallow: true })
      setHeld(true)
      then?.()
      navigator.vibrate?.(10)
      tell.current?.('start')
    }, HOLD_MS)
  }
  const isKey = (e: KeyboardEvent) => e.key === 'Enter' || e.key === ' '
  return {
    held,
    handlers: {
      onClick: (e) => {
        // The click of the touch that held, which was no press.
        if (s.swallow) {
          s.swallow = false
          e.stopPropagation()
        } else press.onClick?.(e)
      },
      // A finger held long is this one's, a right click is a long press as ever.
      onContextMenu: (e) => {
        if (s.held || (e.nativeEvent as globalThis.PointerEvent).pointerType === 'touch') e.preventDefault()
        else press.onContextMenu?.(e)
      },
      onPointerDown: (e) => {
        if (e.button !== 0) return
        const [el, pointer] = [e.currentTarget as HTMLElement, e.pointerId]
        // From here on it is followed off the button; before, a finger that leaves it presses nothing, as ever.
        begin(() => {
          try {
            el.setPointerCapture?.(pointer)
          } catch {
            // It is gone already.
          }
        })
      },
      onPointerMove: (e) => {
        if (!s.held) return
        const el = e.currentTarget as HTMLElement
        const r = el.getBoundingClientRect()
        const scale = r.width && el.offsetWidth ? r.width / el.offsetWidth : 1
        const far =
          Math.hypot(
            Math.max(r.left - e.clientX, 0, e.clientX - r.right),
            Math.max(r.top - e.clientY, 0, e.clientY - r.bottom),
          ) / scale
        if (s.out ? far > BACK : far < OUT) return
        s.out = !s.out
        tell.current?.(s.out ? 'out' : 'back')
      },
      onPointerUp: () => void end(s.out ? 'cancel' : 'release'),
      onPointerCancel: () => void end('cancel'),
      onKeyDown: (e) => {
        if (e.key === 'Escape' && end('cancel')) e.stopPropagation()
        if (!isKey(e)) return
        e.preventDefault()
        if (!e.repeat) begin()
      },
      onKeyUp: (e) => {
        if (!isKey(e)) return
        e.preventDefault()
        const { down } = s
        if (!end('release') && down) press.onClick?.(e as unknown as MouseEvent)
      },
      onBlur: () => void end('cancel'),
    },
  }
}

// ── Colours (catalog enums → CSS variables of styles.css) ───────────────────

const TONE: Record<string, string> = {
  default: 'var(--nui-text)',
  secondary: 'var(--nui-text-secondary)',
  muted: 'var(--nui-muted)',
  faint: 'var(--nui-faint)',
  dim: 'var(--nui-dim)',
  success: 'var(--nui-success-text)',
  warning: 'var(--nui-warning)',
  danger: 'var(--nui-destructive-text)',
  // The app's accent is neutral: the secondary ink (never a brand colour).
  accent: 'var(--nui-text-secondary)',
  attention: 'var(--nui-attention)',
}

export function toneColor(tone: string | null | undefined): string {
  return TONE[tone ?? 'default'] ?? TONE.default
}

export const HUES = ['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const

/** A hue's colour; null for `none` and anything unknown. */
export function hueColor(hue: string | null | undefined): string | null {
  return hue && (HUES as readonly string[]).includes(hue) ? `var(--nui-hue-${hue})` : null
}

/** A hue set as text (a chip's, a badge's label): its darker step in light. */
export function hueText(hue: string | null | undefined): string | null {
  return hue && (HUES as readonly string[]).includes(hue) ? `var(--nui-hue-${hue}-text)` : null
}

/** The hue something is filled with whole (`solid`), the same in both themes. */
export function hueSolid(hue: string | null | undefined): string | null {
  return hueColor(hue) && `var(--nui-solid-${hue})`
}

/** The series colours where none are given: blue, purple, teal, green, amber, rose in turn. */
export function seriesHue(hues: (string | null)[] | null, i: number): string {
  const given = hues?.[i]
  return hueColor(given) ?? `var(--nui-hue-${HUES[i % HUES.length]})`
}

export function badgeColor(variant: string | null): string {
  switch (variant) {
    case 'ok':
      return 'var(--nui-success-text)'
    case 'warn':
      return 'var(--nui-warning)'
    case 'alert':
      return 'var(--nui-destructive-text)'
    case 'accent':
      return 'var(--nui-text-secondary)'
    default:
      return 'var(--nui-text)'
  }
}

export function dotColor(tone: string | null): string {
  switch (tone) {
    case 'ok':
      return 'var(--nui-success)'
    case 'warn':
      return 'var(--nui-warning)'
    case 'alert':
      return 'var(--nui-destructive)'
    case 'accent':
      return 'var(--nui-text-secondary)'
    default:
      return 'var(--nui-faint)'
  }
}

export function chipColor(tone: string | null): string | null {
  switch (tone) {
    case 'accent':
      return 'var(--nui-text-secondary)'
    case 'success':
      return 'var(--nui-success-text)'
    case 'warning':
      return 'var(--nui-warning)'
    case 'danger':
      return 'var(--nui-destructive-text)'
    default:
      return null
  }
}

/** `color` at `percent` % over transparent (a tint, an edge). */
export function mix(color: string, percent: number): string {
  return `color-mix(in srgb, ${color} ${percent}%, transparent)`
}

// ── Icons ────────────────────────────────────────────────────────────────────

/** A catalogue icon (packages/icons, Iconly Bold); an unknown name is a neutral square, logged once. */
export function Icon({
  name,
  size = 16,
  color,
  strokeWidth = 2,
  className,
}: {
  name: string | null | undefined
  size?: number
  color?: string
  strokeWidth?: number
  className?: string
}): ReactNode {
  const host = useContext(HostContext)
  if (!name) return null
  let C = ICONS[name]
  if (!C) {
    host?.logOnce(`icon:${name}`, `unknown icon "${name}": drawn as a square`)
    C = ICONS.square
  }
  return (
    <C
      className={className ? `nui-icon ${className}` : 'nui-icon'}
      size={size}
      strokeWidth={strokeWidth}
      color={color ?? 'currentColor'}
      // Some glyphs fill their shapes with currentColor themselves.
      style={color ? { color } : undefined}
      aria-hidden
      focusable={false}
    />
  )
}

/** Whether a name is one of the catalogue's icons. */
export function knownIcon(name: string): boolean {
  return name in ICONS
}
