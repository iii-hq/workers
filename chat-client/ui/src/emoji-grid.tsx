import { type KeyboardEvent, type Ref, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Known } from './emoji'
import { heightOf, inRows, near, rowWith, step } from './emoji-rows'

export interface EmojiGridHandle {
  /** From the field over it: to the first one. */
  enter(): void
}

/**
 * Emoji to choose from, by group. It is one stop of the Tab key: the arrows go from one to the next, and up from the
 * first row back to where the person came from.
 */
export function EmojiGrid({
  groups,
  onPick,
  onLeave,
  ref,
}: {
  groups: Known['groups']
  onPick: (emoji: string) => void
  onLeave: () => void
  ref?: Ref<EmojiGridHandle>
}) {
  const scroller = useRef<HTMLDivElement>(null)
  // A finger needs more room than a pointer.
  const [size] = useState(() => (matchMedia('(pointer: coarse)').matches ? 44 : 36))
  const [seen, setSeen] = useState({ columns: 8, top: 0, height: 232 })
  /** The one that Tab leads to. `n` counts the keys: only they move the focus, never what is drawn anew. */
  const [{ at, n }, setAt] = useState({ at: 0, n: 0 })
  const rows = useMemo(() => inRows(groups, seen.columns, size), [groups, seen.columns, size])

  // Other emoji begin at the top.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    element.scrollTop = 0
    setAt({ at: 0, n: 0 })
    const look = () =>
      setSeen({
        columns: Math.max(1, Math.floor(element.clientWidth / size)),
        top: element.scrollTop,
        height: element.clientHeight,
      })
    look()
    const watch = new ResizeObserver(look)
    watch.observe(element)
    return () => watch.disconnect()
  }, [groups, size])

  const go = (next: number) => {
    const element = scroller.current
    const row = rows[rowWith(rows, next)]
    if (!element || !row) return
    setAt((now) => ({ at: next, n: now.n + 1 }))
    // The name of a group is seen with its first row.
    const top = rows[rows.indexOf(row) - 1]?.title ? rows[rows.indexOf(row) - 1].top : row.top
    if (top < element.scrollTop) element.scrollTop = top
    else if (row.top + row.height > element.scrollTop + element.clientHeight) {
      element.scrollTop = row.top + row.height - element.clientHeight
    }
  }
  useImperativeHandle(ref, () => ({ enter: () => go(0) }))
  useLayoutEffect(() => {
    if (n > 0) scroller.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus({ preventScroll: true })
  }, [n])

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey || e.metaKey || e.ctrlKey) return
    const next = step(rows, at, e.key)
    if (next === null && e.key !== 'ArrowUp') return
    e.preventDefault()
    if (next === null) onLeave()
    else go(next)
  }

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the keys are for the buttons in it
    <div
      className="tc-emoji__all"
      onKeyDown={onKeyDown}
      onScroll={(e) => {
        const { scrollTop: top } = e.currentTarget
        setSeen((now) => ({ ...now, top }))
      }}
      ref={scroller}
    >
      <div style={{ height: heightOf(rows) }}>
        {near(rows, seen.top, seen.height, size, at).map((row) => (
          <div className="tc-emoji__row" key={row.key} style={{ top: row.top, height: row.height }}>
            {row.title ? <h3>{row.title}</h3> : null}
            {row.emoji.map((e, i) => (
              <button
                aria-label={e.label}
                className="tc-emoji__one"
                key={e.emoji}
                onClick={() => onPick(e.emoji)}
                onFocus={() => setAt((now) => ({ ...now, at: row.first + i }))}
                style={{ width: `${100 / seen.columns}%` }}
                tabIndex={row.first + i === at ? 0 : -1}
                title={e.label}
                type="button"
              >
                {e.emoji}
              </button>
            ))}
          </div>
        ))}
      </div>
    </div>
  )
}
