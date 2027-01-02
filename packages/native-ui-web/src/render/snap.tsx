/**
 * Scroll.snap (catalogue 6): the browser's own scroll snapping brings the content to rest at a child; here is where
 * `at` sends it, what `select` says of the person's own moves, and the buttons of a computer.
 */

import { type CSSProperties, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { type CommonAttrs, Icon } from './core'

export type Snap = 'start' | 'center'

/** How long nothing has moved when it is at rest. */
const REST_MS = 120
const TOUCH = ['touchstart', 'touchend', 'touchcancel'] as const

export interface Snapping {
  ref: (el: HTMLElement | null) => void
  style: CSSProperties
  /** Which way there is more. */
  more: { back: boolean; on: boolean }
  step: (way: 1 | -1) => void
}

/** `list`: what holds the children, the scroller itself or its content. `padding`: the Scroll's, as CSS. */
export function useSnap(
  snap: Snap | null,
  horizontal: boolean,
  at: number | null,
  padding: string | undefined,
  onSelect: (index: number) => void,
): Snapping {
  const [el, ref] = useState<HTMLElement | null>(null)
  const [more, setMore] = useState({ back: false, on: false })
  const told = useRef(onSelect)
  told.current = onSelect
  /** The child it rests at, the last one `select` said, whether the person moves it, and with a finger on it. */
  const now = useRef<{ rests: number | null; said: number | null; person: boolean; finger: boolean }>({
    rests: null,
    said: null,
    person: false,
    finger: false,
  })
  /** What `at` asked while a finger was on it. */
  const later = useRef<(() => void) | null>(null)

  /** Where each child rests, no further than the content's end. */
  const stops = useCallback((): number[] => {
    if (!el || !snap) return []
    const list = horizontal ? el : (el.querySelector(':scope > .nui-scroll-content') ?? el)
    const css = getComputedStyle(horizontal ? el : list)
    const before = Number.parseFloat(horizontal ? css.paddingLeft : css.paddingTop) || 0
    const box = el.getBoundingClientRect()
    // A preview drawn smaller measures smaller.
    const scale = box.width && el.offsetWidth ? box.width / el.offsetWidth : 1
    const [room, most] = horizontal
      ? [el.clientWidth, el.scrollWidth - el.clientWidth]
      : [el.clientHeight, el.scrollHeight - el.clientHeight]
    return [...list.children].map((child) => {
      const r = child.getBoundingClientRect()
      const from = horizontal ? (r.left - box.left) / scale + el.scrollLeft : (r.top - box.top) / scale + el.scrollTop
      const size = (horizontal ? r.width : r.height) / scale
      const to = snap === 'start' ? from - before : from + size / 2 - room / 2
      return Math.min(most, Math.max(0, to))
    })
  }, [el, snap, horizontal])
  const place = useCallback(() => (el ? (horizontal ? el.scrollLeft : el.scrollTop) : 0), [el, horizontal])
  const goTo = useCallback(
    (to: number, atOnce: boolean) => {
      const still = globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches
      const behavior = atOnce || still ? 'instant' : 'smooth'
      el?.scrollTo?.(horizontal ? { left: to, behavior } : { top: to, behavior })
    },
    [el, horizontal],
  )

  useEffect(() => {
    if (!el || !snap) return
    let timer: ReturnType<typeof setTimeout> | undefined
    const look = () => {
      const to = place()
      const most = horizontal ? el.scrollWidth - el.clientWidth : el.scrollHeight - el.clientHeight
      setMore((was) => {
        const next = { back: to > 1, on: to < most - 1 }
        return was.back === next.back && was.on === next.on ? was : next
      })
    }
    const rest = () => {
      const [all, to] = [stops(), place()]
      if (!all.length) return
      const nearest = all.reduce((best, s) => (Math.abs(s - to) < Math.abs(best - to) ? s : best), all[0])
      const index = all.findLastIndex((s) => Math.abs(s - nearest) < 1)
      const { rests, person } = now.current
      now.current = { ...now.current, rests: index, person: false }
      if (!person || index === (rests ?? 0)) return
      now.current.said = index
      told.current(index)
    }
    const scrolled = () => {
      look()
      clearTimeout(timer)
      timer = setTimeout(rest, REST_MS)
    }
    const person = () => {
      now.current.person = true
    }
    const touch = (e: TouchEvent) => {
      now.current.finger = e.touches.length > 0
      if (now.current.finger) return
      later.current?.()
      later.current = null
    }
    look()
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(look)
    observer?.observe(el)
    el.addEventListener('scroll', scrolled, { passive: true })
    for (const event of ['wheel', 'touchmove', 'pointerdown', 'keydown'])
      el.addEventListener(event, person, { passive: true })
    for (const event of TOUCH) el.addEventListener(event, touch, { passive: true })
    return () => {
      clearTimeout(timer)
      observer?.disconnect()
      el.removeEventListener('scroll', scrolled)
      for (const event of ['wheel', 'touchmove', 'pointerdown', 'keydown']) el.removeEventListener(event, person)
      for (const event of TOUCH) el.removeEventListener(event, touch)
    }
  }, [el, snap, horizontal, stops, place])

  const asked = useRef(false)
  useEffect(() => {
    if (!el || !snap || at === null) return
    const first = !asked.current
    asked.current = true
    const go = () => {
      if (at === now.current.said) return
      const all = stops()
      const index = Math.min(all.length - 1, Math.max(0, at))
      if (index < 0) return
      now.current = { ...now.current, rests: index, said: null, person: false }
      goTo(all[index], first)
    }
    if (now.current.finger) later.current = go
    else go()
  }, [el, snap, at, stops, goTo])

  return {
    ref,
    style: snap
      ? {
          scrollSnapType: `${horizontal ? 'x' : 'y'} mandatory`,
          scrollPadding: snap === 'start' ? padding : undefined,
          ...({ '--nui-snap': snap } as CSSProperties),
        }
      : {},
    more,
    step: (way) => {
      const [all, to] = [stops(), place()]
      const next = way > 0 ? all.find((s) => s > to + 1) : all.findLast((s) => s < to - 1)
      if (next === undefined) return
      now.current.person = true
      goTo(next, false)
    },
  }
}

/** A horizontal Scroll that snaps: the scroller, and a button at each side that has more, under the pointer. */
export function SnapRow({
  attrs,
  gap,
  snapping,
  children,
}: {
  attrs: CommonAttrs
  gap: number | undefined
  snapping: Snapping
  children: ReactNode
}): ReactNode {
  const { padding, ...outer } = attrs.style
  const { back, on } = snapping.more
  const button = (way: 'back' | 'on') => (
    <button
      type="button"
      className="nui-snap-more"
      data-way={way}
      aria-label={way === 'back' ? 'Back' : 'Next'}
      tabIndex={-1}
      onClick={() => snapping.step(way === 'back' ? -1 : 1)}
    >
      <Icon name={way === 'back' ? 'chevron-left' : 'chevron-right'} size={16} />
    </button>
  )
  return (
    <div {...attrs} style={outer}>
      <div ref={snapping.ref} className="nui-scroll nui-scroll-h nui-snaps" style={{ ...snapping.style, gap, padding }}>
        {children}
      </div>
      {back ? button('back') : null}
      {on ? button('on') : null}
    </div>
  )
}
