import { Clock } from '@iii-workers/icons'
import { type KeyboardEvent, type Ref, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { type Known, OFTEN_USED } from './emoji'
import { groupAt, heightOf, inRows, near, type Row, rowWith, step } from './emoji-rows'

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

  const seenGroup = groupAt(rows, seen.top)
  const jump = (group: Row) => {
    if (scroller.current) scroller.current.scrollTop = group.top
    setAt((now) => ({ ...now, at: group.first }))
  }

  return (
    <>
      <EmojiGroups at={seenGroup} onGo={jump} rows={rows} />
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the keys are for the buttons in it */}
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
    </>
  )
}

/** A button for each group: 1,800 emoji are a long way to scroll. One stop of the Tab key, too. */
function EmojiGroups({ rows, at, onGo }: { rows: readonly Row[]; at?: Row; onGo: (group: Row) => void }) {
  const groups = rows.filter((row) => row.title)
  if (groups.length < 2) return null
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
    const buttons = [...e.currentTarget.querySelectorAll('button')]
    const next = by && buttons[buttons.indexOf(e.target as HTMLButtonElement) + by]
    if (!next) return
    e.preventDefault()
    next.focus()
    next.click()
  }
  return (
    <div aria-label="Groups" className="tc-emoji__groups" onKeyDown={onKeyDown} role="toolbar">
      {groups.map((group) => (
        <button
          aria-label={group.title}
          aria-pressed={group === at}
          className="tc-emoji__one"
          key={group.key}
          onClick={() => onGo(group)}
          tabIndex={group === at ? 0 : -1}
          title={group.title}
          type="button"
        >
          {group.title === OFTEN_USED ? <Clock size={16} /> : rows[rows.indexOf(group) + 1]?.emoji[0]?.emoji}
        </button>
      ))}
    </div>
  )
}
