import { useEffect, useState } from 'react'

type ObserverClass = new (
  callback: (entries: readonly { intersectionRatio: number }[]) => void,
  options: { threshold: number },
) => { observe(el: Element): void; disconnect(): void }

const observerClass = () =>
  (globalThis as { IntersectionObserver?: ObserverClass }).IntersectionObserver

/** Less of it than this in view is none. */
const SOME = 0.01

/** Tells `changed` whether any of `el` is in view, now and whenever that
 * changes; true where it cannot be known. Returns what ends it. A column one
 * swipe away touches the screen's edge, which `isIntersecting` counts as in
 * view: only area does here. */
export function watchInView(
  el: Element,
  changed: (inView: boolean) => void,
  Observer: ObserverClass | undefined = observerClass(),
): () => void {
  if (!Observer) {
    changed(true)
    return () => {}
  }
  const observer = new Observer(
    (entries) => {
      const last = entries[entries.length - 1]
      if (last) changed(last.intersectionRatio >= SOME)
    },
    { threshold: SOME },
  )
  observer.observe(el)
  return () => observer.disconnect()
}

/**
 * Whether a person can see this page. The console says so (`visible`) for a
 * page kept behind another pane tab, and older ones say nothing; a column
 * that a phone or a scrolled workspace holds off the screen is measured.
 */
export function useOnScreen(el: Element | null, visible = true): boolean {
  const [inView, setInView] = useState(false)
  useEffect(() => {
    if (!el) return
    return watchInView(el, setInView)
  }, [el])
  return visible && inView
}
