import { type FocusEvent, type KeyboardEvent, type RefObject, useMemo, useRef } from 'react'

const ROW = 'article[data-message]'
const CONTROLS = 'a[href], button:not(:disabled), [tabindex="0"]'

/**
 * The messages are one stop of the Tab key: the arrows go from one to the next, Tab goes into what a message offers,
 * and Enter opens its menu.
 */
export function useRows(list: RefObject<HTMLElement | null>) {
  const last = useRef<HTMLDivElement>(null)
  const first = useRef<HTMLDivElement>(null)
  const current = useRef<string | undefined>(undefined)
  const leaving = useRef(false)
  return useMemo(() => {
    const rows = () => [...(list.current?.querySelectorAll<HTMLElement>(ROW) ?? [])]
    /** The key goes on from this end of the list, past every other message. */
    const leave = (end: RefObject<HTMLDivElement | null>) => {
      leaving.current = true
      end.current?.focus()
      leaving.current = false
    }
    const enter = () => {
      if (leaving.current) return
      const all = rows()
      const row = all.find((r) => r.dataset.message === current.current) ?? all.at(-1)
      row?.focus()
    }
    const handlers = {
      onFocus: (e: FocusEvent) => {
        const row = e.target.closest<HTMLElement>(ROW)
        if (row) current.current = row.dataset.message
      },
      onKeyDown: (e: KeyboardEvent) => {
        const target = e.target as HTMLElement
        const row = target.closest<HTMLElement>(ROW)
        // The menu of a message is drawn elsewhere and has keys of its own.
        if (!row || e.defaultPrevented || e.altKey || e.metaKey || e.ctrlKey) return
        const all = rows()
        const at = all.indexOf(row)
        const go = (to: HTMLElement | undefined) => {
          e.preventDefault()
          to?.focus()
        }
        if (e.key === 'ArrowUp') go(all[at - 1])
        else if (e.key === 'ArrowDown' && !target.closest('.tc-tool--more')) go(all[at + 1])
        else if (e.key === 'Home') go(all[0])
        else if (e.key === 'End') go(all.at(-1))
        else if (e.key === 'Enter' && target === row) {
          e.preventDefault()
          row.querySelector<HTMLElement>('.tc-tool--more')?.click()
        } else if (e.key === 'Tab') {
          const controls = [...row.querySelectorAll<HTMLElement>(CONTROLS)].filter(
            (c) => c.tabIndex >= 0 && c.offsetParent !== null,
          )
          if (e.shiftKey) {
            if (target === row) leave(first)
            else if (target === controls[0]) go(row)
          } else if (controls.length === 0 || target === controls.at(-1)) leave(last)
        }
      },
    }
    const stop = (end: RefObject<HTMLDivElement | null>) => (
      // biome-ignore lint/a11y/noNoninteractiveTabindex: it hands the focus to a message at once
      <div aria-label="Messages" className="tc-stop" onFocus={enter} ref={end} role="group" tabIndex={0} />
    )
    return { handlers, before: stop(first), after: stop(last) }
  }, [list])
}
