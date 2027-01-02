/**
 * Layout (design §6.2): Column, Row, Box, Scroll, Spacer, Divider. A Column (or a Row) that stretches
 * fills its block children across; controls with a size of their own (`nui-natural`: a button, a pill, an
 * icon) keep it unless they say `alignSelf: stretch` or `width: -1`, as the app's hosts do.
 */

import { type CSSProperties, type ReactNode, useContext, useEffect, useRef, useState } from 'react'
import { typesByTag } from '../host/catalog'
import type { HostNode, HostTree } from '../host/tree'
import {
  common,
  InVerticalScrollContext,
  InWidgetContext,
  ItemContext,
  paddingCss,
  read,
  subscribed,
  useFire,
  useHost,
} from './core'
import { Layers } from './layer'
import { Children, type NodeComponent, type NodeProps } from './node'
import { type Snap, SnapRow, useSnap } from './snap'

const CROSS: Record<string, CSSProperties['alignItems']> = {
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  stretch: 'stretch',
}

const MAIN: Record<string, CSSProperties['justifyContent']> = {
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  spaceBetween: 'space-between',
  spaceAround: 'space-around',
}

/** boxAlign → [vertical, horizontal] of the grid's cell. */
const BOX: Record<string, [string, string]> = {
  topStart: ['start', 'start'],
  topCenter: ['start', 'center'],
  topEnd: ['start', 'end'],
  centerStart: ['center', 'start'],
  center: ['center', 'center'],
  centerEnd: ['center', 'end'],
  bottomStart: ['end', 'start'],
  bottomCenter: ['end', 'center'],
  bottomEnd: ['end', 'end'],
}

function Column({ p, parent }: NodeProps): ReactNode {
  const align = p.en('align') ?? 'stretch'
  const attrs = common(p, parent, align === 'stretch' ? 'nui-column nui-stretch' : 'nui-column', {
    gap: p.num('gap') || undefined,
    alignItems: CROSS[align],
    justifyContent: MAIN[p.en('justify') ?? 'start'],
  })
  return (
    <div {...attrs}>
      <Children node={p.node} slot={0} parent="column" />
    </div>
  )
}

/** What keeps its own height in a Row that stretches, on every phone. */
const NATURAL = new Set(
  'Icon Badge StatusDot Spinner Image Spacer Button IconButton Chip Avatar Gauge Dial Pin Ring'.split(' '),
)
const typeOf = (node: HostNode) => typesByTag.get(node.type)?.name ?? ''

/** Whether a phone makes the child of a stretching Row as tall as there is room. */
function fills(child: HostNode): boolean {
  const height = read(child, 'height', null)
  if (read(child, 'visible', null) === false || typeOf(child) === 'Sheet') return false
  if (typeof height === 'number') return height === -1
  const own = read(child, 'alignSelf', null)
  if (own !== null) return own === 'stretch'
  if (typeOf(child) === 'Switch') return read(child, 'label', null) !== null
  if (typeOf(child) === 'Countdown') return read(child, 'kind', null) === 'bar'
  return !NATURAL.has(typeOf(child))
}

/**
 * Whether a phone gives this Row, which stretches, all the height there is: nothing says its height, a child fills
 * it, and there is an end to fill up to (in a vertical scroller there is none). Here, as on a desktop, it is as tall
 * as its tallest child, so a screen that a phone would empty looks right: the preview says so.
 */
function takesTheHeight(tree: HostTree, row: HostNode, inWidget: boolean): boolean {
  const parentOf = (n: HostNode) => (n.parent ? tree.nodes.get(n.parent.id) : undefined)
  const number = (n: HostNode, name: string) => Number(read(n, name, null) ?? 0)
  const first = parentOf(row)
  if (!first || read(row, 'height', null) !== null) return false
  if (typeOf(first) === 'Row') {
    const own = read(row, 'alignSelf', null)
    if (own === 'stretch' || (own === null && read(first, 'align', null) === 'stretch')) return false
  } else if (number(row, 'weight') > 0) return false
  if (!(row.slots.get(0) ?? []).some((id) => fills(tree.nodes.get(id) as HostNode))) return false
  for (let up: HostNode | undefined = first; up; up = parentOf(up)) {
    const type = typeOf(up)
    if (type === 'List' || type === 'DataGrid' || type === 'Sheet') return false
    if (type === 'Scroll' && read(up, 'axis', null) !== 'horizontal' && !inWidget) return false
    if (number(up, 'height') > 0) return true
  }
  return true
}

function Row({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const inWidget = useContext(InWidgetContext)
  const scope = useContext(ItemContext)
  const align = p.en('align') ?? 'center'
  const wrap = p.bool('wrap')
  const takes = align === 'stretch' && !wrap && !scope && takesTheHeight(host.tree, p.node, inWidget)
  const name = p.str('testTag') ? `Row "${p.str('testTag')}"` : `Row (node ${p.node.id})`
  useEffect(() => {
    if (!takes) return
    host.logOnce(
      `stretch:${name}`,
      `${name} stretches and has no height: on a phone it takes all there is and leaves none to what comes after it. Give it a height or a weight, or leave align out`,
    )
  }, [host, takes, name])
  const gap = p.num('gap') || undefined
  const attrs = common(p, parent, align === 'stretch' && !wrap ? 'nui-row nui-stretch' : 'nui-row', {
    gap,
    alignItems: wrap && align === 'stretch' ? 'flex-start' : CROSS[align],
    justifyContent: MAIN[p.en('justify') ?? 'start'],
    flexWrap: wrap ? 'wrap' : undefined,
  })
  return (
    <div {...attrs}>
      <Children node={p.node} slot={0} parent="row" />
    </div>
  )
}

function Box({ p, parent }: NodeProps): ReactNode {
  const [v, h] = BOX[p.en('contentAlign') ?? 'topStart'] ?? BOX.topStart
  const attrs = common(p, parent, 'nui-box', { alignItems: v, justifyItems: h })
  const box = useRef<HTMLDivElement>(null)
  const inWidget = useContext(InWidgetContext)
  const scope = useContext(ItemContext)
  return (
    <>
      <div {...attrs} ref={box} data-hover={p.node.slots.get(2)?.length && !inWidget ? '' : undefined}>
        <Children node={p.node} slot={0} parent="box" />
      </div>
      {inWidget ? null : <Layers p={p} parent={parent} box={box} inTemplate={scope !== null} />}
    </>
  )
}

/**
 * Pull to refresh on the web: at the top of `el`, a wheel or a touch pulling further down past a threshold.
 * `onRefresh` runs once per pull.
 */
export function usePullToRefresh(el: HTMLElement | null, enabled: boolean, onRefresh: () => void): void {
  const cb = useRef(onRefresh)
  cb.current = onRefresh
  useEffect(() => {
    if (!el || !enabled) return
    let pulled = 0
    let armed = true
    let startY: number | null = null
    let reset: ReturnType<typeof setTimeout> | null = null
    const fire = () => {
      if (!armed) return
      armed = false
      cb.current()
    }
    const onWheel = (e: WheelEvent) => {
      if (el.scrollTop > 0 || e.deltaY >= 0) {
        pulled = 0
        return
      }
      pulled -= e.deltaY
      if (reset) clearTimeout(reset)
      reset = setTimeout(() => {
        pulled = 0
        armed = true
      }, 400)
      if (pulled > 240) fire()
    }
    const onTouchStart = (e: TouchEvent) => {
      startY = el.scrollTop <= 0 ? (e.touches[0]?.clientY ?? null) : null
      armed = true
    }
    const onTouchMove = (e: TouchEvent) => {
      if (startY === null) return
      if ((e.touches[0]?.clientY ?? startY) - startY > 72) fire()
    }
    const onTouchEnd = () => {
      startY = null
    }
    el.addEventListener('wheel', onWheel, { passive: true })
    el.addEventListener('touchstart', onTouchStart, { passive: true })
    el.addEventListener('touchmove', onTouchMove, { passive: true })
    el.addEventListener('touchend', onTouchEnd, { passive: true })
    return () => {
      if (reset) clearTimeout(reset)
      el.removeEventListener('wheel', onWheel)
      el.removeEventListener('touchstart', onTouchStart)
      el.removeEventListener('touchmove', onTouchMove)
      el.removeEventListener('touchend', onTouchEnd)
    }
  }, [el, enabled])
}

/** The spinner row a scroller shows at its top while it refreshes. */
export function RefreshRow(): ReactNode {
  return (
    <div className="nui-refresh-row" role="status" aria-label="Refreshing">
      <span className="nui-spinner" style={{ width: 16, height: 16 }} />
    </div>
  )
}

function Scroll({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const scope = useContext(ItemContext)
  const inWidget = useContext(InWidgetContext)
  const inVertical = useContext(InVerticalScrollContext)
  const [el, setEl] = useState<HTMLDivElement | null>(null)
  const horizontal = p.en('axis') === 'horizontal'
  const refreshes = !horizontal && !scope && subscribed(p, 'refresh')
  const refreshing = p.bool('refreshing')
  const id = p.node.id
  usePullToRefresh(el, refreshes, () => {
    host.setLocal(id, 'refreshing', true)
    host.emit(id, 'refresh')
  })
  const snap = p.en('snap')
  // Ignored in a widget and in a Scroll inside another on its axis.
  const snaps = snap !== 'none' && !inWidget && (horizontal || !inVertical)
  const snapping = useSnap(
    snaps ? (snap as Snap) : null,
    horizontal,
    p.num('at'),
    paddingCss(p.raw('padding')),
    (index) => fire(p.node, 'select', [index]),
  )
  const gap = p.num('gap') || undefined
  // In a widget nothing scrolls: a plain column, cut at the cell's edge.
  if (inWidget && !horizontal) {
    return (
      <div {...common(p, parent, 'nui-column nui-stretch nui-widget-cut', { gap })}>
        <Children node={p.node} slot={0} parent="column" />
      </div>
    )
  }
  const attrs = common(
    p,
    parent,
    horizontal ? 'nui-scroll nui-scroll-h' : 'nui-scroll nui-scroll-v nui-stretch',
    horizontal ? { gap } : {},
  )
  if (horizontal) {
    const children = <Children node={p.node} slot={0} parent="scrollH" />
    if (!snaps) return <div {...attrs}>{children}</div>
    return (
      <SnapRow attrs={common(p, parent, 'nui-snap')} gap={gap} snapping={snapping}>
        {children}
      </SnapRow>
    )
  }
  const both = (node: HTMLDivElement | null) => {
    setEl(node)
    snapping.ref(node)
  }
  // The padding goes inside the scrolling content, so it scrolls with it.
  const { padding, ...outer } = attrs.style
  return (
    <div
      {...attrs}
      className={snaps ? `${attrs.className} nui-snaps` : attrs.className}
      style={{ ...outer, ...snapping.style }}
      ref={both}
    >
      {refreshes && refreshing ? <RefreshRow /> : null}
      <div className="nui-scroll-content nui-stretch" style={{ gap, padding }}>
        <InVerticalScrollContext.Provider value={true}>
          <Children node={p.node} slot={0} parent="scrollV" />
        </InVerticalScrollContext.Provider>
      </div>
    </div>
  )
}

function Spacer({ p, parent }: NodeProps): ReactNode {
  const size = p.num('size') ?? 0
  return <div {...common(p, parent, 'nui-spacer nui-natural', { width: size, height: size })} aria-hidden />
}

function Divider({ p, parent }: NodeProps): ReactNode {
  const inset = p.num('inset') ?? 0
  const vertical = p.bool('vertical')
  return (
    <hr
      {...common(
        p,
        parent,
        vertical ? 'nui-divider nui-divider-v' : 'nui-divider',
        vertical ? { marginBlock: inset || undefined } : { marginInline: inset || undefined },
      )}
      aria-orientation={vertical ? 'vertical' : 'horizontal'}
    />
  )
}

export const LAYOUT_COMPONENTS: Record<string, NodeComponent> = { Column, Row, Box, Scroll, Spacer, Divider }
