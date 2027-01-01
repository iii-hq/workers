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

/**
 * The phone's own back (the edge swipe, Android's button) leaves a screen
 * one level in, instead of leaving the ADE. While `active`, one history
 * entry stands for the screen; going back pops it and calls `onBack`, and a
 * way out through the page's own button takes the entry with it.
 */
export function usePhoneBack(active: boolean, onBack: () => void): void {
  const onBackRef = useRef(onBack)
  onBackRef.current = onBack
  useEffect(() => {
    if (!active) return
    const token = `${Date.now()}-${Math.random()}`
    window.history.pushState({ ...window.history.state, [BACK_KEY]: token }, '')
    let popped = false
    const onPop = () => {
      if (window.history.state?.[BACK_KEY] === token) return
      popped = true
      onBackRef.current()
    }
    window.addEventListener('popstate', onPop)
    return () => {
      window.removeEventListener('popstate', onPop)
      // Only our own entry, and only while it is the one on top: a route
      // pushed over it since is somebody else's to leave.
      if (!popped && window.history.state?.[BACK_KEY] === token)
        window.history.back()
    }
  }, [active])
}
