/**
 * HtmlView (catalogue 6, and catalogue 7's `page`, `resize`, `fold` and `cover`), and the sealed page that it and a
 * Canvas show. A browser has no web view of its own to seal: the page is a document in a sandboxed frame inside
 * another, whose Content-Security-Policy it inherits, so it asks nothing of the network and goes nowhere.
 */

import { placePage, resizeTo } from '@iii-dev/native-ui/surface'
import {
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import { textOf } from '../host/files'
import type { WebHost } from '../host/host'
import { common, InWidgetContext, ItemContext, useFire, useHost } from './core'
import { Failure, useBox, useFile, usePicture } from './files'
import type { NodeComponent, NodeProps } from './node'

// ── The sealed page ──────────────────────────────────────────────────────────

const POLICY =
  "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; worker-src blob:; form-action 'none'; base-uri 'none'; frame-src 'none'"

/**
 * What the host puts before the page's own script: no peer connection, a link that only tells, Escape. The page can't
 * tell for the person: what comes without `pass`, which only this script has, is dropped.
 */
const boot = (pass: string) => `<script>(() => {
  for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection']) {
    Object.defineProperty(window, name, { value: undefined, configurable: false })
  }
  const tell = window.parent.parent.postMessage.bind(window.parent.parent)
  // An <a>, an <area> of a picture, an SVG's <a>, which may have its address in xlink:href.
  const address = (n) =>
    /^(a|area)$/.test(n.localName) ? (n.getAttribute('href') ?? n.getAttributeNS('http://www.w3.org/1999/xlink', 'href')) : null
  addEventListener('click', (e) => {
    const link = e.composedPath().find((n) => address(n) !== null)
    const href = link && address(link)
    if (!link || e.defaultPrevented || /^(#|\\s*javascript:)/i.test(href)) return
    e.preventDefault()
    if (e.isTrusted) tell({ pass: '${pass}', link: href }, '*')
  })
  addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !e.defaultPrevented) tell({ pass: '${pass}', escape: true }, '*')
  })
  document.currentScript.remove()
})()</script>`

const attribute = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;')

/** The frame around the page: the policy and nothing else. The doctype stays first, or the page is drawn in quirks. */
export function sealed(html: string, theme: string, pass: string): string {
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html)?.[0] ?? ''
  const page = `${doctype}${boot(pass)}${html.slice(doctype.length)}`
  const fill = `position:absolute;inset:0;width:100%;height:100%;border:0;color-scheme:${theme}`
  return `<!DOCTYPE html><meta name="color-scheme" content="${theme}"><meta http-equiv="Content-Security-Policy" content="${POLICY}"><iframe style="${fill}" sandbox="allow-scripts" srcdoc="${attribute(page)}"></iframe>`
}

/** Whether `name` shows its page: only in a host that says the pages are its own (WebHostOptions.ownPages). */
export function showsPages(host: WebHost, name: string): boolean {
  if (host.options.ownPages) return true
  host.logOnce(`page:${name}`, `${name}: its page isn't shown: the host doesn't say it is its own (ownPages)`)
  return false
}

export interface SealedPageProps {
  html: string
  title: string
  /** The size it is laid out at, and how large it is drawn. */
  w: number
  h: number
  scale: number
  hidden?: boolean
  onReady: () => void
  onLink: (href: string) => void
  onEscape?: () => void
}

export function SealedPage({ html, title, w, h, scale, hidden, ...on }: SealedPageProps): ReactNode {
  const host = useHost()
  const { theme } = useSyncExternalStore(host.subscribe, host.getState, host.getState).env
  const frame = useRef<HTMLIFrameElement>(null)
  const calls = useRef(on)
  calls.current = on
  const [drawn, setDrawn] = useState('')
  // biome-ignore lint/correctness/useExhaustiveDependencies: another theme alone doesn't load the page again
  const [doc, pass] = useMemo(() => {
    const pass = `${Math.random()}${Math.random()}`
    return [sealed(html, theme, pass), pass]
  }, [html])
  useEffect(() => {
    const hear = (e: MessageEvent) => {
      const page = (frame.current?.contentWindow as unknown as Window[] | null)?.[0]
      if (!page || e.source !== page) return
      const said = (e.data ?? {}) as { pass?: string; link?: unknown; escape?: boolean }
      if (said.pass !== pass) return
      if (typeof said.link === 'string') calls.current.onLink(said.link)
      if (said.escape) calls.current.onEscape?.()
    }
    window.addEventListener('message', hear)
    return () => window.removeEventListener('message', hear)
  }, [pass])
  return (
    <iframe
      ref={frame}
      className="nui-page-frame"
      title={title}
      sandbox="allow-scripts"
      srcDoc={doc}
      onLoad={() => {
        setDrawn(doc)
        calls.current.onReady()
      }}
      style={{
        width: w,
        height: h,
        transform: scale === 1 ? undefined : `scale(${scale})`,
        visibility: hidden ? 'hidden' : undefined,
        colorScheme: theme,
        // White until it draws; then a page that says it has a dark side has the browser's own dark behind it.
        background: drawn === doc ? 'Canvas' : undefined,
      }}
    />
  )
}

// ── HtmlView ─────────────────────────────────────────────────────────────────

interface PageSize {
  w: number
  h?: number
}
interface Resize {
  min: number
  max: number
  stops?: { w: number; h?: number; label?: string }[]
}

const isNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const has = (v: Json, ...names: string[]): v is { [key: string]: Json } =>
  v !== null && typeof v === 'object' && !Array.isArray(v) && names.every((n) => isNumber(v[n]))

/** In a widget, in a List template and in a host that doesn't say `ownPages`: its label, nothing else. */
export function LabelOnly({ p, parent }: NodeProps): ReactNode {
  return <div {...common(p, parent, 'nui-label-only nui-t-small nui-one-line')}>{p.text('label')}</div>
}

function HtmlView(props: NodeProps): ReactNode {
  const host = useHost()
  const inWidget = useContext(InWidgetContext)
  const item = useContext(ItemContext)
  return inWidget || item || !showsPages(host, 'HtmlView') ? <LabelOnly {...props} /> : <View {...props} />
}

function View({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const { node } = p
  const [el, setEl] = useState<HTMLElement | null>(null)
  const box = useBox(el)
  const given = p.str('html')
  const file = useFile(given === null ? p.raw('src') : null, 'page', textOf)
  const html = given ?? file.value
  const [ready, setReady] = useState<string | null>(null)
  const cover = usePicture(p.raw('cover'))

  const asked = p.raw('page')
  const page = has(asked, 'w') ? asked : null
  const wanted = p.raw('resize')
  const resize = page && has(wanted, 'min', 'max') ? (wanted as unknown as Resize) : null
  // What the person set stays until the script sets page again, to the value it had too.
  const [own, setOwn] = useState<{ asked: number | undefined; size: PageSize } | null>(null)
  const size: PageSize | null =
    own && own.asked === node.asked && page
      ? own.size
      : page && { w: page.w as number, ...(isNumber(page.h) ? { h: page.h } : {}) }
  const measured = box[0] > 0 && box[1] > 0
  const placed = size && measured ? placePage(box, size, { resize: resize !== null }) : null
  const radius = page && placed && isNumber(page.radius) ? page.radius * placed.scale : 0

  const { error } = file
  useEffect(() => {
    if (error) fire(node, 'error', [`${error.code}: ${error.message}`])
  }, [error, fire, node])

  const frame = placed ? [Math.round(placed.w), Math.round(placed.h), placed.scale] : null
  const says = frame?.join(' ')
  // biome-ignore lint/correctness/useExhaustiveDependencies: said each time one of its three numbers is another
  useEffect(() => {
    if (frame) fire(node, 'frame', frame)
  }, [says, fire, node])

  const at = placed?.at ?? { x: 0, y: 0, w: box[0], h: box[1] }
  const attrs = common(p, parent, 'nui-html', p.num('height') === null && !p.num('weight') ? { height: 400 } : {})
  const sheet: CSSProperties = { left: at.x, top: at.y, width: at.w, height: at.h, borderRadius: radius || undefined }
  return (
    <section ref={setEl} {...attrs} aria-label={p.text('label')} data-page={page ? true : undefined}>
      {html === null || error ? null : (
        <div className="nui-html-sheet" style={sheet}>
          <SealedPage
            key={html}
            html={html}
            title={p.text('label')}
            w={placed?.w ?? box[0]}
            h={placed?.h ?? box[1]}
            scale={placed?.scale ?? 1}
            onReady={() => {
              setReady(html)
              fire(node, 'ready')
            }}
            onLink={(href) => fire(node, 'link', [href])}
          />
          {page && p.bool('fold') ? <span className="nui-html-fold" /> : null}
        </div>
      )}
      {cover.value && !error && (html === null || ready !== html) ? (
        <div className="nui-html-sheet nui-html-cover" style={sheet}>
          <img src={cover.value} alt="" draggable={false} />
        </div>
      ) : null}
      {error ? <Failure code={error.code} retry={file.retry} /> : null}
      {!error && (html === null || ready !== html) ? <span className="nui-html-loading" /> : null}
      {placed && resize && size && !error
        ? (['left', 'right'] as const).map((side) => (
            <Handle
              key={side}
              side={side}
              size={{ w: placed.w, h: size.h }}
              scale={placed.scale}
              at={side === 'left' ? at.x - 44 : at.x + at.w}
              middle={at.y + at.h / 2}
              resize={resize}
              onSize={(next) => setOwn({ asked: node.asked, size: next })}
              onEnd={(next) => {
                const { w, h } = placePage(box, next, { resize: true })
                fire(node, 'end', [Math.round(w), Math.round(h)])
              }}
            />
          ))
        : null}
    </section>
  )
}

interface HandleProps {
  side: 'left' | 'right'
  size: PageSize
  scale: number
  at: number
  middle: number
  resize: Resize
  onSize: (size: PageSize) => void
  onEnd: (size: PageSize) => void
}

/** What is beside the page, 44 px wide: a drag takes twice what it moved, as the page stays in the middle. */
function Handle({ side, size, scale, at, middle, resize, onSize, onEnd }: HandleProps): ReactNode {
  const from = useRef<{ x: number; size: PageSize; scale: number; now: PageSize } | null>(null)
  const stops = (resize.stops ?? []).filter((s) => isNumber(s?.w) && s.w >= resize.min && s.w <= resize.max)
  const move = (e: PointerEvent) => {
    const start = from.current
    if (!start) return
    const out = side === 'left' ? start.x - e.clientX : e.clientX - start.x
    start.now = resizeTo(start.size, start.scale, out, resize)
    onSize(start.now)
  }
  const end = () => {
    if (from.current) onEnd(from.current.now)
    from.current = null
  }
  const key = (e: KeyboardEvent) => {
    const arrow = { ArrowLeft: side === 'left' ? 10 : -10, ArrowRight: side === 'left' ? -10 : 10 }[e.key]
    const widths = stops.map((s) => s.w).sort((a, b) => a - b)
    const { minPageWidth, maxPageWidth } = catalog.limits
    const to = {
      PageUp: widths.find((w) => w > size.w),
      PageDown: widths.findLast((w) => w < size.w),
      Home: resize.min,
      End: resize.max,
    }[e.key]
    if (arrow === undefined && to === undefined) return
    e.preventDefault()
    const least = Math.max(resize.min, minPageWidth)
    const w = Math.min(resize.max, maxPageWidth, Math.max(least, to ?? size.w + (arrow ?? 0)))
    // An arrow goes 10 at a time, past a stop's reach too: only its height follows the stops.
    const next = { ...resizeTo({ ...size, w }, 1, 0, resize), w }
    onSize(next)
    onEnd(next)
  }
  return (
    <div
      className="nui-html-handle"
      style={{ left: at, top: middle - 52 }}
      role="slider"
      tabIndex={0}
      aria-label="Width"
      aria-valuemin={resize.min}
      aria-valuemax={resize.max}
      aria-valuenow={Math.round(size.w)}
      aria-valuetext={stops.find((s) => s.w === size.w)?.label ?? `${Math.round(size.w)}`}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture?.(e.pointerId)
        from.current = { x: e.clientX, size, scale, now: size }
      }}
      onPointerMove={move}
      onPointerUp={end}
      onPointerCancel={end}
      onKeyDown={key}
    />
  )
}

export const PAGE_COMPONENTS: Record<string, NodeComponent> = { HtmlView }
