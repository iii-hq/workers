import { useEffect, useLayoutEffect, useRef, useSyncExternalStore } from 'react'

/**
 * What the phone's shell and the screens in it tell each other.
 *
 * The bottom bar belongs to root screens: a screen one level in (an open
 * conversation) holds it away while it is on show, and lets it back when it
 * leaves. Counted, so two holders never fight over one flag.
 */
let holds = 0
const listeners = new Set<() => void>()

function notify() {
  for (const listener of listeners) listener()
}

export function holdPhoneBar(): () => void {
  holds += 1
  notify()
  let released = false
  return () => {
    if (released) return
    released = true
    holds -= 1
    notify()
  }
}

/** Keep the bottom bar away while `held`. Before paint, so it never blinks. */
export function useHoldPhoneBar(held: boolean): void {
  useLayoutEffect(() => (held ? holdPhoneBar() : undefined), [held])
}

export function usePhoneBarHeld(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => holds > 0,
    () => false,
  )
}

const BACK_KEY = 'iiiPhoneBack'
/** Entries of an earlier load belong to screens that are gone. */
const LOAD = `${Date.now()}-${Math.random()}`

/** The screens open over one another now, the one on top last. */
const screens: { onBack: () => void }[] = []
let settling = false
/** Our own way back is under way: the `popstate` to come is not the person's. */
let leaving = false

/** How many screens the history entry on show stands for. */
function entryDepth(): number {
  const mark = window.history.state?.[BACK_KEY]
  return mark?.load === LOAD ? mark.depth : 0
}

/**
 * Gives every open screen its entry and takes away the ones of screens that
 * are gone. Once per commit, so a screen that replaces another keeps its
 * entry, and two that close together leave in one step.
 */
function settle() {
  if (settling || leaving) return
  settling = true
  queueMicrotask(() => {
    settling = false
    const extra = entryDepth() - screens.length
    if (extra > 0) {
      leaving = true
      if (extra === 1) window.history.back()
      else window.history.go(-extra)
      return
    }
    for (let depth = entryDepth() + 1; depth <= screens.length; depth += 1)
      window.history.pushState(
        { ...window.history.state, [BACK_KEY]: { load: LOAD, depth } },
        '',
      )
  })
}

function onPop() {
  if (leaving) {
    leaving = false
    settle()
    return
  }
  for (const screen of screens.slice(entryDepth()).reverse()) screen.onBack()
}

/**
 * The phone's own back (the edge swipe, Android's button) leaves a screen
 * one level in, instead of leaving the ADE. While `active`, one history
 * entry stands for the screen; going back pops it and calls `onBack`, and a
 * way out through the page's own button takes the entry with it. Screens may
 * open over one another: back leaves the one on top.
 */
export function usePhoneBack(active: boolean, onBack: () => void): void {
  const onBackRef = useRef(onBack)
  onBackRef.current = onBack
  useEffect(() => {
    if (!active) return
    const screen = { onBack: () => onBackRef.current() }
    if (screens.length === 0) window.addEventListener('popstate', onPop)
    screens.push(screen)
    settle()
    return () => {
      screens.splice(screens.indexOf(screen), 1)
      settle()
    }
  }, [active])
}
