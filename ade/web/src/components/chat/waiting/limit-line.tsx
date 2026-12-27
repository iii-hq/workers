import { Hourglass } from '@iii-workers/icons'
import { useLayoutEffect, useRef } from 'react'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import { InlineButton, type ThreadNowItem } from './ThreadNow'

/** The line of a chat that stands at its usage limit, with what the person can do. */
export function limitLine(
  limit: LimitWaitEntry,
  readOnly: boolean,
): ThreadNowItem {
  return {
    id: 'limit',
    icon: <Hourglass />,
    title: limit.line,
    wraps: true,
    live: true,
    problem: limit.error ?? undefined,
    actions: readOnly ? undefined : <LimitActions limit={limit} />,
  }
}

function LimitActions({ limit }: { limit: LimitWaitEntry }) {
  const buttonsRef = useRef<HTMLSpanElement>(null)
  // "Try now" takes the whole line away. Whoever pressed it with the keyboard
  // goes on in the chat, not at the top of the page.
  useLayoutEffect(() => {
    const buttons = buttonsRef.current
    return () => {
      if (!buttons?.contains(document.activeElement)) return
      const chat = buttons.closest<HTMLElement>('[tabindex="-1"]')
      // Not when the chat itself goes, or something else took the focus.
      queueMicrotask(() => {
        if (chat?.isConnected && document.activeElement === document.body) {
          chat.focus({ preventScroll: true })
        }
      })
    }
  }, [])
  return (
    <span ref={buttonsRef} className="contents">
      {limit.actions.map(({ action, label }, place) => (
        <InlineButton
          // By its place: a press replaces the buttons, and the focus stays
          // on the one that stands there next.
          // biome-ignore lint/suspicious/noArrayIndexKey: as above
          key={place}
          disabled={limit.busy}
          onClick={() => void limit.press(action)}
        >
          {label}
        </InlineButton>
      ))}
    </span>
  )
}
