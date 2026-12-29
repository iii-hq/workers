import {
  type ComponentProps,
  createContext,
  type ReactNode,
  use,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

// Taken over from T3 Code (apps/web/src/components/chat/ThreadNow.tsx, MIT,
// notice in ade/NOTICE): the same lines, in iii's colours and sizes.

interface Disclosure {
  readonly open: boolean
  readonly setOpen: (open: boolean) => void
  readonly panelId: string
}
const DisclosureContext = createContext<Disclosure | null>(null)

export function useThreadNowDisclosure(): Disclosure {
  const context = use(DisclosureContext)
  if (!context) throw new Error('outside a line of ThreadNow')
  return context
}

/** A line of the chat's state for its end. */
export interface ThreadNowItem {
  readonly id: string
  readonly icon: ReactNode
  readonly title: ReactNode
  readonly description?: ReactNode
  /** A running clock, before the actions. It goes before the words are cut. */
  readonly clock?: ReactNode
  readonly actions?: ReactNode
  readonly details?: ReactNode
  /** The title is read in full: it wraps, and the actions go under it where
   *  they no longer fit. For a line whose end is the point, such as a time. */
  readonly wraps?: boolean
  /** The title is spoken when it changes. */
  readonly live?: boolean
  /** What went wrong, under the line and spoken. */
  readonly problem?: string
}

/** Whoever pressed it with the keyboard goes on in the chat when it goes, not at
 *  the top of the page. */
function useLeavesFocusInChat() {
  const ref = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    const button = ref.current
    return () => {
      if (!button || document.activeElement !== button) return
      const chat = button.closest<HTMLElement>('[tabindex="-1"]')
      // Not when the chat itself goes, or something else took the focus.
      queueMicrotask(() => {
        if (chat?.isConnected && document.activeElement === document.body) {
          chat.focus({ preventScroll: true })
        }
      })
    }
  }, [])
  return ref
}

/** A word that is a button. It keeps the text's size and gets a finger-sized
 *  area on touch. Off, it keeps the focus: a button that is pressed goes off
 *  under the finger, and the keyboard must not lose its place. */
export function InlineButton({
  tone = 'default',
  className,
  disabled = false,
  onClick,
  ...props
}: Omit<ComponentProps<typeof Pressable>, 'ref'> & {
  tone?: 'default' | 'muted'
}) {
  const ref = useLeavesFocusInChat()
  return (
    <Pressable
      ref={ref}
      data-slot="inline-button"
      aria-disabled={disabled || undefined}
      onClick={disabled ? undefined : onClick}
      className={cn(
        'relative cursor-pointer rounded-xs font-medium underline-offset-2 outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50 aria-disabled:cursor-default aria-disabled:no-underline aria-disabled:opacity-50',
        'pointer-coarse:after:absolute pointer-coarse:after:-inset-x-1.5 pointer-coarse:after:-inset-y-3.5',
        tone === 'muted' ? 'text-ink-faint hover:text-ink' : 'text-ink',
        className,
      )}
      {...props}
    />
  )
}

/** One line of the chat's state: icon, title, detail, then actions. */
function ThreadNowLine({
  item,
  announce = false,
}: {
  readonly item: ThreadNowItem
  /** Spoken when it appears; only for something that needs the person. */
  readonly announce?: boolean
}) {
  const [open, setOpen] = useState(false)
  const panelId = useId()
  const lineRef = useRef<HTMLDivElement>(null)
  const textRef = useRef<HTMLSpanElement>(null)
  const measuredRef = useRef<string | null>(null)
  // Only layout knows whether the text fits. An action that would only repeat
  // the text shows when it does not.
  const measure = useCallback(() => {
    const words = textRef.current
    if (!words) return
    lineRef.current?.toggleAttribute(
      'data-text-cut-off',
      words.scrollWidth > words.clientWidth,
    )
  }, [])
  // New words can overflow without a resize. The same ones aren't measured
  // again: a running answer draws this with every piece of its text.
  useLayoutEffect(() => {
    const words = textRef.current?.textContent ?? null
    if (words === measuredRef.current) return
    measuredRef.current = words
    measure()
  })
  useEffect(() => {
    if (!textRef.current || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(textRef.current)
    return () => observer.disconnect()
  }, [measure])
  return (
    <DisclosureContext value={{ open, setOpen, panelId }}>
      <div data-thread-now="" className="@container/now">
        <div
          ref={lineRef}
          className="group/now flex min-w-0 items-baseline gap-1.5 text-ink-faint text-sm"
        >
          <span
            aria-hidden
            className="flex size-4 shrink-0 translate-y-0.5 items-center justify-center self-start [&_svg]:size-4"
          >
            {item.icon}
          </span>
          {/* What wraps does so beside the icon, under its first word. */}
          <div
            className={cn(
              'flex min-w-0 items-baseline gap-x-3',
              item.wraps && 'flex-wrap gap-y-1',
            )}
          >
            {/* The actions stay outside: a clock in here would be read out
                every second. */}
            <span
              role={announce ? 'alert' : item.live ? 'status' : undefined}
              dir="auto"
              ref={textRef}
              className={cn('min-w-0', !item.wraps && 'truncate')}
            >
              {item.title}
              {item.description ? (
                <>
                  {' '}
                  <span className="ms-0.5 opacity-75">{item.description}</span>
                </>
              ) : null}
            </span>
            {/* It gives way first: with too little room the clock wraps to a
                second line, which is cut off. */}
            {item.clock ? (
              <span className="flex h-[1lh] min-w-0 shrink-[9999] flex-wrap overflow-hidden">
                <span aria-hidden>{'\u200b'}</span>
                <span className="shrink-0">{item.clock}</span>
              </span>
            ) : null}
            {item.actions ? (
              <span className="flex shrink-0 items-baseline gap-2.5">
                {item.actions}
              </span>
            ) : null}
          </div>
        </div>
        {item.problem ? (
          <p role="alert" className="mt-1 ps-5.5 text-alert text-sm">
            {item.problem}
          </p>
        ) : null}
        {open ? item.details : null}
      </div>
    </DisclosureContext>
  )
}

/** What the chat is doing now, at its end: what needs the person, then what
 *  goes on without them. */
export function ThreadNow({
  attention,
  lines,
}: {
  readonly attention: ThreadNowItem | null
  readonly lines: readonly ThreadNowItem[]
}) {
  if (!attention && lines.length === 0) return null
  // One block: its lines stand closer together than messages do.
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {/* One list, so a line that moves to the top or away from it stays the
          same: its Details open, its button in focus, and not read out again. */}
      {(attention ? [attention, ...lines] : lines).map((line) => (
        <ThreadNowLine
          key={line.id}
          item={line}
          announce={line === attention}
        />
      ))}
    </div>
  )
}
