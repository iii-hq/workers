/** A row of a view: something that was said, where, and what can be done with it. Threads, Activity, Later, Drafts… */

import { Button, uiClasses } from '@iii-dev/console-ui'
import { type KeyboardEvent, type ReactNode, useEffect, useRef } from 'react'
import { Said } from './custom'

const said = (words: ReactNode) => (typeof words === 'string' ? <Said text={words} /> : words)

export function Hit({
  glyph,
  who,
  where,
  at,
  title,
  text,
  foot,
  actions,
  fresh,
  strong,
  selected,
  onOpen,
}: {
  glyph: ReactNode
  who: ReactNode
  where?: ReactNode
  /** As it is written: see `useWhen`. */
  at?: string
  title?: ReactNode
  text?: ReactNode
  foot?: ReactNode
  /** Buttons at the end of the row. */
  actions?: ReactNode
  /** It came since the person looked last. */
  fresh?: boolean
  strong?: boolean
  selected?: boolean
  /** Without it there is nothing to open: the row still is one of the keyboard's. */
  onOpen?: () => void
}) {
  const inside = (
    <>
      {glyph}
      <span className="tc-hit__body">
        <span className="tc-hit__head">
          <strong>{who}</strong>
          <span>{said(where)}</span>
          {fresh ? <span aria-label="New" className="tc-hit__new" role="img" /> : null}
          {at ? <time>{at}</time> : null}
        </span>
        {title ? <span className="tc-hit__title">{title}</span> : null}
        {text ? <span className="tc-hit__text">{said(text)}</span> : null}
        {foot ? <span className="tc-hit__foot">{foot}</span> : null}
      </span>
    </>
  )
  const data = {
    'data-selected': selected ? 'true' : undefined,
    'data-strong': strong ? '' : undefined,
  }
  if (!actions)
    return (
      <button {...data} className={`${uiClasses.listItem} tc-hit`} data-hit="" onClick={onOpen} type="button">
        {inside}
      </button>
    )
  return (
    <div {...data} className={`${uiClasses.listItem} tc-hit tc-hit--acts`} data-still={onOpen ? undefined : ''}>
      <button aria-disabled={!onOpen || undefined} className="tc-hit__open" data-hit="" onClick={onOpen} type="button">
        {inside}
      </button>
      <span className="tc-hit__acts">{actions}</span>
    </div>
  )
}

/** In the place of a row that was done with, until the view closes. */
export function Undone({ children, onUndo }: { children: ReactNode; onUndo: () => void }) {
  const button = useRef<HTMLButtonElement>(null)
  // The button that was pressed is gone with its row: the keyboard goes on here.
  useEffect(() => {
    if (document.activeElement === document.body) button.current?.focus()
  }, [])
  return (
    <div className="tc-undone" role="status">
      <span>{children}</span>
      <Button data-hit="" onClick={onUndo} ref={button} size="sm" type="button" variant="ghost">
        Undo
      </Button>
    </div>
  )
}

/**
 * Rows that are one stop of the Tab key: up and down go from one to the next, right goes to what a row offers and
 * left back to it.
 */
export function Hits({ label, children }: { label: string; children: ReactNode }) {
  const list = useRef<HTMLElement>(null)
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (e.defaultPrevented || e.altKey || e.metaKey || e.ctrlKey) return
    const target = e.target as HTMLElement
    const rows = [...(list.current?.querySelectorAll<HTMLElement>('[data-hit]') ?? [])]
    const row = target.closest('.tc-hit--acts')
    const own = target.matches('[data-hit]') ? target : row?.querySelector<HTMLElement>('[data-hit]')
    const at = own ? rows.indexOf(own) : -1
    // A menu that is open, or a field, has keys of its own.
    if (at < 0) return
    const beside = [...(row?.querySelectorAll<HTMLElement>('button:not(:disabled)') ?? [])]
    const to = {
      ArrowDown: rows[at + 1],
      ArrowUp: rows[at - 1],
      Home: rows[0],
      End: rows.at(-1),
      ArrowRight: beside[beside.indexOf(target) + 1],
      ArrowLeft: beside[beside.indexOf(target) - 1],
    }[e.key]
    if (!to) return
    e.preventDefault()
    to.focus()
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the keys are for the buttons in it
    <section aria-label={label} className="tc-threads" onKeyDown={onKeyDown} ref={list}>
      {children}
    </section>
  )
}
