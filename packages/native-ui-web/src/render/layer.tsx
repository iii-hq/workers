/**
 * What a Box has over the page (catalogue 13, `layer` in catalog.json): `above`, on top of it, and `hover`, at its end
 * while a pointer is over it. Where they go is the kit's own rule (`@iii-dev/native-ui/layer`).
 */
import { HOVER, hoverTop, placeAbove } from '@iii-dev/native-ui/layer'
import {
  type CSSProperties,
  type ReactNode,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { createPortal } from 'react-dom'
import { OverlayContext, read, subscribed, useFire, useHost } from './core'
import { Children, type NodeProps, slotIds } from './node'

const ABOVE = 1
const HOVERED = 2

type Edges = { left: number; top: number; right: number; bottom: number }

/** An element's edges in the host's own px, whatever scale it is drawn at. */
function edges(el: Element, host: HTMLElement): Edges {
  const [r, o] = [el.getBoundingClientRect(), host.getBoundingClientRect()]
  const scale = o.width / host.offsetWidth || 1
  const at = (v: number, from: number) => (v - from) / scale
  return { left: at(r.left, o.left), top: at(r.top, o.top), right: at(r.right, o.left), bottom: at(r.bottom, o.top) }
}

/** Calls `place` now and in each frame, for as long as it is there: the page may move under it in any way. */
function useEachFrame(on: boolean, place: () => void): void {
  const latest = useRef(place)
  latest.current = place
  useEffect(() => {
    if (!on) return
    let frame = 0
    const again = () => {
      latest.current()
      frame = requestAnimationFrame(again)
    }
    again()
    return () => cancelAnimationFrame(frame)
  }, [on])
}

/** Draws again when one of these nodes changes: whether the layer shows is its children's to say. */
function useNodes(ids: readonly number[]): void {
  const host = useHost()
  const key = ids.join()
  const subscribe = useCallback(
    (again: () => void) => {
      const stops = key ? key.split(',').map((id) => host.subscribeNode(Number(id), again)) : []
      return () => {
        for (const stop of stops) stop()
      }
    },
    [host, key],
  )
  useSyncExternalStore(subscribe, () => ids.map((id) => host.tree.nodes.get(id)?.version).join())
}

/** The same place again is no news. */
function usePlaced<T extends CSSProperties>() {
  const [at, set] = useState<T | null>(null)
  return [at, (next: T) => set((was) => (JSON.stringify(was) === JSON.stringify(next) ? was : next))] as const
}

function Above({ p, box }: { p: NodeProps['p']; box: RefObject<HTMLElement | null> }): ReactNode {
  const host = useContext(OverlayContext)
  const fire = useFire()
  const layer = useRef<HTMLDivElement>(null)
  const inner = useRef<HTMLDivElement>(null)
  const { tree } = useHost()
  const [at, place] = usePlaced()
  const hears = subscribed(p, 'dismiss')
  const ids = slotIds(p.node, ABOVE)
  useNodes(ids)
  const widths = ids.flatMap((id) => {
    const child = tree.nodes.get(id)
    if (!child || read(child, 'visible', null) === false) return []
    const width = read(child, 'width', null)
    return [typeof width === 'number' ? width : null]
  })
  const shows = widths.length > 0
  const said = widths.filter((w): w is number => w !== null && w !== -1)
  const wide = widths.includes(-1) || !said.length ? null : Math.max(...said)

  useEachFrame(shows && host !== null, () => {
    const el = box.current
    if (!el || !host || !inner.current) return
    const b = edges(el, host)
    const page = el.closest('.nui-page')
    const under = page?.querySelector(':scope > .nui-top-bar')
    const top = under ? edges(under, host).bottom : page ? edges(page, host).top : 0
    const [x, y, w, h] = placeAbove({
      page: { width: host.offsetWidth, top, bottom: host.offsetHeight },
      box: [b.left, b.top, b.right - b.left, b.bottom - b.top],
      wants: [wide, inner.current.scrollHeight],
    })
    // From its bottom while it is over the Box, so that what is cut is its top.
    place({ left: x, width: w, height: h, top: y, justifyContent: y < b.top ? 'flex-end' : 'flex-start' })
  })

  const away = useRef(() => {})
  away.current = () => fire(p.node, 'dismiss')
  useEffect(() => {
    if (!shows || !hears) return
    const inside = (e: Event) => {
      const to = e.target as Node
      return Boolean(layer.current?.contains(to) || box.current?.contains(to))
    }
    const press = (e: PointerEvent) => {
      if (inside(e)) return
      // The press does nothing else: neither does the click that it ends in.
      e.preventDefault()
      e.stopPropagation()
      const click = (c: Event) => {
        c.preventDefault()
        c.stopPropagation()
      }
      window.addEventListener('click', click, { capture: true, once: true })
      setTimeout(() => window.removeEventListener('click', click, { capture: true }), 700)
      away.current()
    }
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return
      e.preventDefault()
      away.current()
    }
    window.addEventListener('pointerdown', press, { capture: true })
    window.addEventListener('keydown', key)
    return () => {
      window.removeEventListener('pointerdown', press, { capture: true })
      window.removeEventListener('keydown', key)
    }
  }, [shows, hears, box])

  if (!shows || !host) return null
  return createPortal(
    <div ref={layer} className="nui-above" data-above={p.node.id} style={at ?? { visibility: 'hidden' }}>
      <div ref={inner} className="nui-above-in nui-stretch">
        <Children node={p.node} slot={ABOVE} parent="column" />
      </div>
    </div>,
    host,
  )
}

/** The innermost Box under the pointer that has something to show; it stays while a menu is open. */
function Hovered({ p, box }: { p: NodeProps['p']; box: RefObject<HTMLElement | null> }): ReactNode {
  const host = useContext(OverlayContext)
  const own = useRef<HTMLDivElement>(null)
  const [over, setOver] = useState(false)
  const [at, place] = usePlaced()

  useEffect(() => {
    if (!host) return
    const shown = (to: EventTarget | null) => {
      const el = to as Element | null
      if (own.current?.contains(el)) return true
      return el?.closest?.('[data-hover]') === box.current
    }
    const move = (e: PointerEvent) => {
      if (host.querySelector('.nui-dialog-layer')) return
      setOver(e.pointerType !== 'touch' && shown(e.target))
    }
    const leave = () => {
      if (!host.querySelector('.nui-dialog-layer')) setOver(false)
    }
    const focus = (e: FocusEvent) => {
      const to = (e.type === 'focusin' ? e.target : e.relatedTarget) as Element | null
      if (own.current?.contains(to) && to?.matches(':focus-visible')) setOver(true)
      else if (own.current?.contains(e.target as Element)) leave()
    }
    host.addEventListener('pointerover', move)
    host.addEventListener('pointermove', move)
    host.addEventListener('pointerleave', leave)
    host.addEventListener('focusin', focus)
    host.addEventListener('focusout', focus)
    return () => {
      host.removeEventListener('pointerover', move)
      host.removeEventListener('pointermove', move)
      host.removeEventListener('pointerleave', leave)
      host.removeEventListener('focusin', focus)
      host.removeEventListener('focusout', focus)
    }
  }, [host, box])

  useEachFrame(over && host !== null, () => {
    const el = box.current
    if (!el || !host) return
    const b = edges(el, host)
    const scroller = el.closest('.nui-list, .nui-scroll')
    const view = scroller ? edges(scroller, host).top : Number.NEGATIVE_INFINITY
    place({
      top: hoverTop({ box: [b.left, b.top, b.right - b.left, b.bottom - b.top], view }),
      right: host.offsetWidth - b.right + HOVER[1],
    })
  })

  if (!over || !host) return null
  return createPortal(
    <div ref={own} className="nui-hover" style={at ?? { visibility: 'hidden' }}>
      <Children node={p.node} slot={HOVERED} parent="row" />
    </div>,
    host,
  )
}

/** What a Box has over the page; nothing in a widget, and no layer in a List's template. */
export function Layers({
  p,
  box,
  inTemplate,
}: NodeProps & { box: RefObject<HTMLElement | null>; inTemplate: boolean }) {
  return (
    <>
      {!inTemplate && slotIds(p.node, ABOVE).length ? <Above p={p} box={box} /> : null}
      {slotIds(p.node, HOVERED).length ? <Hovered p={p} box={box} /> : null}
    </>
  )
}
