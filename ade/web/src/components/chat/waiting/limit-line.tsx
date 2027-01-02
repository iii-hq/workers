import { Hourglass } from '@iii-workers/icons'
import { useLayoutEffect, useRef } from 'react'
import { ComposerBanner } from '@/components/ui/ComposerBanner'
import { Pressable } from '@/components/ui/Pressable'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'

export function LimitLine({
  limit,
  readOnly = false,
}: {
  limit: LimitWaitEntry
  readOnly?: boolean
}) {
  const { line, error } = limit
  const split = line.indexOf('. ')
  const status = (
    <span role="status" className="min-w-0 break-words">
      {split < 0 ? (
        line
      ) : (
        <>
          {line.slice(0, split)}
          <span className="sr-only">.</span>{' '}
          <span className="text-ink-faint">{line.slice(split + 2)}</span>
        </>
      )}
    </span>
  )
  const problem = error && (
    <p role="alert" className="px-3 break-words text-alert">
      {error}
    </p>
  )
  if (readOnly)
    return (
      <div data-limit-line="" className="text-sm">
        {status}
        {problem}
      </div>
    )
  return (
    <ComposerBanner.Root data-limit-line="">
      <ComposerBanner.Row className="flex-wrap">
        <ComposerBanner.Content className="basis-auto">
          <span className="flex min-w-0 items-center gap-2 py-1.5 pe-2">
            <Hourglass aria-hidden className="size-4 shrink-0 text-ink-faint" />
            {status}
          </span>
        </ComposerBanner.Content>
        <LimitActions limit={limit} />
      </ComposerBanner.Row>
      {problem}
    </ComposerBanner.Root>
  )
}

function LimitActions({ limit }: { limit: LimitWaitEntry }) {
  const buttonsRef = useRef<HTMLSpanElement>(null)
  /** The button with the focus. React tells of no blur when it removes one. */
  const focusedRef = useRef<HTMLElement | null>(null)
  // Fewer buttons than before, and the one with the focus is gone: when the
  // limit is back, two become one.
  useLayoutEffect(() => {
    if (!focusedRef.current || focusedRef.current.isConnected) return
    focusedRef.current = null
    if (document.activeElement !== document.body) return
    const buttons = buttonsRef.current
    const next =
      buttons?.querySelector<HTMLElement>('button:last-of-type') ??
      buttons?.closest<HTMLElement>('[tabindex="-1"]')
    next?.focus({ preventScroll: true })
  })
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
    <span
      ref={buttonsRef}
      className="ms-auto flex max-w-full flex-wrap justify-end"
    >
      {limit.actions.map(({ action, label }, place) => (
        <Pressable
          // By its place: a press replaces the buttons, and the focus stays
          // on the one that stands there next.
          // biome-ignore lint/suspicious/noArrayIndexKey: as above
          key={place}
          aria-disabled={limit.busy || undefined}
          className="min-h-control-touch min-w-control-touch cursor-pointer rounded-md px-2 font-medium hover:underline aria-disabled:cursor-default aria-disabled:opacity-50"
          onFocus={(event) => {
            focusedRef.current = event.currentTarget
          }}
          onBlur={(event) => {
            // Another window took it: this button gets it back.
            if (document.activeElement === event.currentTarget) return
            focusedRef.current = null
          }}
          onClick={limit.busy ? undefined : () => void limit.press(action)}
        >
          {label}
        </Pressable>
      ))}
    </span>
  )
}
