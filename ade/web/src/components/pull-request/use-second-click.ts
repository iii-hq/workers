// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/useInlineActionConfirm.ts.
import type { BaseUIEvent } from '@base-ui/react/types'
import { type KeyboardEvent, type MouseEvent, useRef, useState } from 'react'

const HOLDS_MS = 3_000
/** Sooner than that after the press before, nobody has read the question. */
export const SOONEST_MS = 500

interface Armed {
  subject: string
  action: string
  element: HTMLElement
  /** When it was. */
  at: number
  /** The same for one arming, so React attaches it once. Taking it off again,
   * because the button went or is about something else, takes it back. */
  ref: (node: HTMLElement | null) => (() => void) | undefined
}

/**
 * A click arms a button, and only the second one does it. After three seconds,
 * with Escape, a press elsewhere or another window in front it is as before.
 * Unlike T3's, two quick clicks or presses and a key held down count once.
 *
 * `subject`: everything the click stands for, such as the commit. When that
 * changes in between, the second click is a first one again.
 */
export function useSecondClick(subject: string) {
  const [armed, setArmed] = useState<Armed | null>(null)
  if (armed && armed.subject !== subject) setArmed(null)
  const active = armed?.subject === subject ? armed : null
  /** The last press, also one that didn't count. */
  const pressedAt = useRef(0)

  const arm = (action: string, element: HTMLElement) => {
    const entry: Armed = {
      subject,
      action,
      element,
      at: Date.now(),
      ref: (node) => {
        if (!node) return undefined
        const listeners = new AbortController()
        const { signal } = listeners
        const release = () =>
          setArmed((current) => (current === entry ? null : current))
        const page = node.ownerDocument
        const view = page.defaultView ?? window
        page.addEventListener(
          'pointerdown',
          ({ target }) => {
            if (target instanceof Node && !node.contains(target)) release()
          },
          { capture: true, signal },
        )
        view.addEventListener(
          'keydown',
          (event) => {
            if (event.key !== 'Escape') return
            event.preventDefault()
            event.stopPropagation()
            release()
          },
          { capture: true, signal },
        )
        view.addEventListener('blur', release, { signal })
        const timer = setTimeout(release, HOLDS_MS)
        return () => {
          listeners.abort()
          clearTimeout(timer)
          release()
        }
      },
    }
    setArmed(entry)
  }

  return {
    isArmed: (action: string) => active?.action === action,
    props: (action: string, onConfirm: () => void) => ({
      ref: active?.action === action ? active.ref : undefined,
      onKeyDown: (event: KeyboardEvent<HTMLElement>) => {
        if (event.repeat && (event.key === 'Enter' || event.key === ' '))
          event.preventDefault()
      },
      onClick: (event: MouseEvent<HTMLElement>) => {
        // A menu would close over a click that doesn't count.
        const ignore = () =>
          (event as Partial<BaseUIEvent<typeof event>>).preventBaseUIHandler?.()
        const now = Date.now()
        const since = now - pressedAt.current
        pressedAt.current = now
        if (event.detail > 1) return ignore()
        if (
          active?.action === action &&
          active.element === event.currentTarget
        ) {
          // On a busy page the click can come before the timer that ends it.
          const isOver = now - active.at >= HOLDS_MS
          if (!isOver && since >= SOONEST_MS) {
            setArmed(null)
            onConfirm()
            return
          }
          ignore()
          if (!isOver) return
        }
        arm(action, event.currentTarget)
      },
      onBlur: () => setArmed(null),
    }),
  }
}
