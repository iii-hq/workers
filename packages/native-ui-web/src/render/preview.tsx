/**
 * The public face: `<NativeUiPreview>` runs a bundle in a Web Worker and draws it in its box, following the
 * box's width (wide at 720 px and up), the page's theme, the tab's visibility and the network; and
 * `mountNativeUi(el, options)`, the same for a page without React of its own. With `widget` it draws one of
 * the app's widgets in a Home cell instead of a page.
 */

import { type CSSProperties, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import type { Json, JsonObject } from '../host/catalog'
import {
  type CallHandler,
  type Env,
  type LogEntry,
  type ObserverHandler,
  WebHost,
  type WebHostOptions,
  type WidgetMount,
} from '../host/host'
import { HostView } from './view'

/** The width at which a window is `wide` (catalog env.windowClass). */
export const WIDE_AT = 720

export interface NativeUiPreviewProps {
  /** The bundle: the exact output of `buildNativeUi` (or give `src`). */
  bundle?: string
  /** Where to fetch the bundle from, when `bundle` is not given. */
  src?: string
  /** The namespace the bundle was built with (`iii.call` and `iii.on` reach `<ns>::…` only). */
  ns: string
  /** The page the first card shows (default `root`), and its params. */
  page?: string
  params?: JsonObject
  /**
   * One of the app's widgets, in a cell, instead of the page: another id restarts the app; another size, box
   * or params goes to the running widget in place (`surface`, `params`).
   */
  widget?: WidgetMount
  /** Env over the defaults (`platform: 'web'`, the browser's locale). */
  env?: Partial<Env>
  /** `dark` or `light`; by default the page's (`<html data-theme>` or `class="dark"`, else the system's). */
  theme?: 'dark' | 'light'
  /** Forces the window class; by default `wide` from 720 px of the preview's width. */
  windowClass?: 'compact' | 'wide'
  /** Fake engine functions by id (`docs::weather`): what `iii.call` reaches. */
  calls?: Record<string, CallHandler>
  /** Fake observed functions by id: what `iii.on` reaches. */
  observers?: Record<string, ObserverHandler>
  /** The moment the app lives in as it starts, epoch ms (WebHostOptions.now); by default the real one. */
  now?: number
  /** The storage's initial content (in memory). */
  storage?: Record<string, Json>
  /** The VM's console and the host's notes. */
  onLog?: (entry: LogEntry) => void
  /** The running host, for tooling (a wire log, a reset button). Called again after a restart with a new bundle. */
  onHost?: (host: WebHost | null) => void
  /** Advanced: anything else of the host's options (a custom `vm`, `watchdogMs`, `openUrl`). */
  hostOptions?: Partial<WebHostOptions>
  className?: string
  style?: CSSProperties
}

/** The page's theme: `<html data-theme>`, `<html class="dark">`, else the system's. */
function pageTheme(): 'dark' | 'light' {
  if (typeof document === 'undefined') return 'dark'
  const root = document.documentElement
  const attr = root.dataset.theme
  if (attr === 'dark' || attr === 'light') return attr
  if (root.classList.contains('dark')) return 'dark'
  if (root.classList.contains('light')) return 'light'
  return typeof matchMedia === 'function' && matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark'
}

function usePageTheme(enabled: boolean): 'dark' | 'light' {
  const [theme, setTheme] = useState<'dark' | 'light'>(() => pageTheme())
  useEffect(() => {
    if (!enabled || typeof document === 'undefined') return
    const update = () => setTheme(pageTheme())
    update()
    const mo = new MutationObserver(update)
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'class'] })
    const mq = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null
    mq?.addEventListener('change', update)
    return () => {
      mo.disconnect()
      mq?.removeEventListener('change', update)
    }
  }, [enabled])
  return theme
}

/** Fetches `src` when no bundle text is given. */
function useBundle(bundle: string | undefined, src: string | undefined): { text: string | null; error: string | null } {
  const [state, setState] = useState<{ src?: string; text: string | null; error: string | null }>({
    text: null,
    error: null,
  })
  useEffect(() => {
    if (bundle !== undefined || !src) return
    let live = true
    setState({ src, text: null, error: null })
    fetch(src)
      .then((r) => {
        if (!r.ok) throw new Error(`${r.status} ${r.statusText}`)
        return r.text()
      })
      .then(
        (text) => live && setState({ src, text, error: null }),
        (e: unknown) => live && setState({ src, text: null, error: `Couldn't load the bundle: ${String(e)}` }),
      )
    return () => {
      live = false
    }
  }, [bundle, src])
  if (bundle !== undefined) return { text: bundle, error: null }
  return state.src === src ? state : { text: null, error: null }
}

/** A delegating record: the host reads the latest `calls` / `observers` without restarting. */
function live<T>(ref: { current: Record<string, T> | undefined }): Record<string, T> {
  return new Proxy({} as Record<string, T>, {
    get: (_, key) => (typeof key === 'string' ? ref.current?.[key] : undefined),
    has: (_, key) => typeof key === 'string' && !!ref.current && key in ref.current,
    ownKeys: () => Object.keys(ref.current ?? {}),
    getOwnPropertyDescriptor: (_, key) =>
      typeof key === 'string' && ref.current && key in ref.current
        ? { configurable: true, enumerable: true, value: ref.current[key] }
        : undefined,
  })
}

/** What a box says of itself as env's width and height; nothing before it is laid out. */
function boxOf(el: HTMLElement | null): Pick<Env, 'width' | 'height'> {
  return el?.clientWidth ? { width: el.clientWidth, height: el.clientHeight } : {}
}

/** Runs a native-ui bundle and draws it, filling its box (give the box a height). */
export function NativeUiPreview(props: NativeUiPreviewProps): ReactNode {
  const { bundle, src, ns, page, params, widget, env, theme, windowClass, now, storage, className, style } = props
  const { text, error } = useBundle(bundle, src)
  const box = useRef<HTMLDivElement>(null)
  const [host, setHost] = useState<WebHost | null>(null)
  const followed = usePageTheme(theme === undefined)
  const shownTheme = theme ?? followed
  const callsRef = useRef(props.calls)
  callsRef.current = props.calls
  const observersRef = useRef(props.observers)
  observersRef.current = props.observers
  const logRef = useRef(props.onLog)
  logRef.current = props.onLog
  const onHostRef = useRef(props.onHost)
  onHostRef.current = props.onHost
  const extraRef = useRef(props.hostOptions)
  extraRef.current = props.hostOptions
  const envRef = useRef({ env, shownTheme, windowClass })
  envRef.current = { env, shownTheme, windowClass }
  const widgetRef = useRef(widget)
  widgetRef.current = widget
  // What restarts the app: another bundle, namespace, page, params, moment or initial storage, or another widget.
  const identity = useMemo(
    () => JSON.stringify([ns, page ?? null, params ?? null, storage ?? null, widget?.id ?? null, now ?? null]),
    [ns, page, params, storage, widget?.id, now],
  )

  useLayoutEffect(() => {
    if (text === null) return
    const [ns0, page0, params0, storage0, , now0] = JSON.parse(identity) as [
      string,
      string | null,
      JsonObject | null,
      JsonObject | null,
      string | null,
      number | null,
    ]
    const size = boxOf(box.current)
    const width = size.width ?? 0
    const e = envRef.current
    const h = new WebHost({
      ...extraRef.current,
      bundle: text,
      ns: ns0,
      page: page0 ?? undefined,
      params: params0 ?? undefined,
      storage: storage0 ?? undefined,
      now: now0 ?? undefined,
      widget: widgetRef.current,
      env: {
        ...size,
        ...e.env,
        theme: e.shownTheme,
        windowClass: e.windowClass ?? (width >= WIDE_AT ? 'wide' : 'compact'),
        visible: typeof document === 'undefined' || document.visibilityState !== 'hidden',
        online: typeof navigator === 'undefined' || navigator.onLine !== false,
      },
      calls: live(callsRef),
      observers: live(observersRef),
      onLog: (entry) => logRef.current?.(entry),
    })
    setHost(h)
    onHostRef.current?.(h)
    h.start()
    return () => {
      onHostRef.current?.(null)
      h.dispose()
    }
  }, [text, identity])

  // The box says its size, and its width decides the window class; what the caller gives wins.
  useEffect(() => {
    const el = box.current
    if (!host || !el) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let said = 0
    const say = () => {
      said = Date.now()
      const { width, height } = envRef.current.env ?? {}
      const size = boxOf(el)
      host.setEnv({
        width: width ?? size.width,
        height: height ?? size.height,
        windowClass: windowClass ?? (el.clientWidth >= WIDE_AT ? 'wide' : 'compact'),
      })
    }
    // At most ten times a second while it is dragged (catalog.json › env.width), and always where it stops.
    const update = () => {
      clearTimeout(timer)
      timer = setTimeout(say, Math.max(0, said + 100 - Date.now()))
    }
    say()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(update)
    ro.observe(el)
    return () => {
      clearTimeout(timer)
      ro.disconnect()
    }
  }, [host, windowClass])

  useEffect(() => {
    host?.setEnv({ theme: shownTheme })
  }, [host, shownTheme])

  // The widget's cell and params go to the running widget in place.
  const cellKey = JSON.stringify(widget ? [widget.size ?? null, widget.w ?? null, widget.h ?? null] : null)
  useEffect(() => {
    const cur = host?.getState().widget
    if (!host || !cur || cellKey === 'null') return
    const [size, w, h] = JSON.parse(cellKey) as [WidgetMount['size'] | null, number | null, number | null]
    const next = size ?? cur.size
    if (next !== cur.size || (w !== null && w !== cur.w) || (h !== null && h !== cur.h))
      host.resizeWidget(next, w ?? undefined, h ?? undefined)
  }, [host, cellKey])
  const paramsKey = JSON.stringify(widget?.params ?? null)
  useEffect(() => {
    const cur = host?.getState().widget
    if (!host || !cur || paramsKey === 'null' || paramsKey === JSON.stringify(cur.params)) return
    host.setWidgetParams(JSON.parse(paramsKey) as JsonObject)
  }, [host, paramsKey])

  // Env the caller gives later goes to the running app.
  const envKey = JSON.stringify(env ?? null)
  useEffect(() => {
    if (host && envKey !== 'null') host.setEnv(JSON.parse(envKey) as Partial<Env>)
  }, [host, envKey])

  // visible: the tab is shown and the preview is on screen; online: the browser's.
  useEffect(() => {
    const el = box.current
    if (!host || !el) return
    let onScreen = true
    const update = () => host.setEnv({ visible: document.visibilityState !== 'hidden' && onScreen })
    const io =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver((entries) => {
            onScreen = entries.some((x) => x.isIntersecting)
            update()
          })
    io?.observe(el)
    const net = () => host.setEnv({ online: navigator.onLine !== false })
    document.addEventListener('visibilitychange', update)
    window.addEventListener('online', net)
    window.addEventListener('offline', net)
    return () => {
      io?.disconnect()
      document.removeEventListener('visibilitychange', update)
      window.removeEventListener('online', net)
      window.removeEventListener('offline', net)
    }
  }, [host])

  return (
    <div ref={box} className={className ? `nui-preview ${className}` : 'nui-preview'} style={style}>
      {host && text !== null ? (
        <HostView host={host} />
      ) : (
        <div className="nui-root nui-host" data-theme={shownTheme}>
          {error ? (
            <div className="nui-failure" role="alert">
              <div className="nui-t-small nui-failure-detail">{error}</div>
            </div>
          ) : (
            <div className="nui-loading">
              <span className="nui-spinner" style={{ width: 20, height: 20 }} />
            </div>
          )}
        </div>
      )}
    </div>
  )
}

export interface MountedNativeUi {
  /** New props (the bundle, the theme, the fakes…): re-renders, restarting the app when its identity changes. */
  update(props: Partial<NativeUiPreviewProps>): void
  /** The running host (null while it loads). */
  readonly host: WebHost | null
  unmount(): void
}

/** `<NativeUiPreview>` into `el`, for a page without React of its own. */
export function mountNativeUi(el: HTMLElement, options: NativeUiPreviewProps): MountedNativeUi {
  const root: Root = createRoot(el)
  let props = options
  let current: WebHost | null = null
  const render = () =>
    root.render(
      <NativeUiPreview
        {...props}
        style={{ height: '100%', ...props.style }}
        onHost={(h) => {
          current = h
          props.onHost?.(h)
        }}
      />,
    )
  render()
  return {
    update(next) {
      props = { ...props, ...next }
      render()
    },
    get host() {
      return current
    },
    unmount() {
      root.unmount()
    },
  }
}
