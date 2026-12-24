'use client'

import { NativeUiStill } from '@iii-dev/native-ui-web'
import type { NodeView } from '@iii-dev/native-ui-web/host'
import { useEffect, useMemo, useRef, useState } from 'react'
import { calls } from '@/lib/fixtures'

/** The width a page thumbnail is laid out at (a phone, or a wide window) before it is scaled into its pane. */
const PAGE_WIDTH = { compact: 390, wide: 760 }

export interface ThumbProps {
  tree: NodeView
  place: 'page' | 'inline'
  /** When the scene's timestamps were written (THUMB_CLOCK). */
  clock: number
  /** A page drawn as a wide window would show it (ListDetail's two panes). */
  wide?: boolean
}

/**
 * A component's picture in the catalogue: its scene drawn by the web port with no VM. It draws in the browser
 * only (the timestamps read the clock and the locale, the charts measure their box); the pane keeps its size
 * until then.
 */
export function Thumb({ tree, place, clock, wide }: ThumbProps) {
  const box = useRef<HTMLDivElement>(null)
  const [now, setNow] = useState<number | null>(null)
  const [size, setSize] = useState<{ w: number; h: number } | null>(null)

  useEffect(() => setNow(Date.now()), [])

  useEffect(() => {
    const el = box.current
    if (place !== 'page' || !el) return
    const measure = () => setSize({ w: el.clientWidth, h: el.clientHeight })
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [place])

  const shifted = useMemo(() => (now === null ? null : rebase(tree, now - clock)), [tree, clock, now])

  if (place === 'page') {
    const width = PAGE_WIDTH[wide ? 'wide' : 'compact']
    const scale = size && size.w > 0 ? size.w / width : 0
    return (
      <div ref={box} className="thumb thumb-page">
        {shifted && scale > 0 ? (
          <NativeUiStill
            tree={shifted}
            place="page"
            windowClass={wide ? 'wide' : 'compact'}
            style={{
              width,
              height: (size?.h ?? 0) / scale,
              transform: `scale(${scale})`,
              transformOrigin: 'top left',
            }}
          />
        ) : null}
      </div>
    )
  }
  return <div className="thumb">{shifted ? <NativeUiStill tree={shifted} calls={calls} ns="docs" /> : null}</div>
}

/** The tree with every Timestamp moved by `shift` ms, so "5 minutes ago" stays five minutes ago. */
function rebase(node: NodeView, shift: number): NodeView {
  const at = node.props?.at
  const props =
    node.type === 'Timestamp' && typeof at === 'number' && node.props ? { ...node.props, at: at + shift } : node.props
  const slots = node.slots
    ? Object.fromEntries(Object.entries(node.slots).map(([name, list]) => [name, list.map((c) => rebase(c, shift))]))
    : undefined
  return { ...node, ...(props ? { props } : {}), ...(slots ? { slots } : {}) }
}
