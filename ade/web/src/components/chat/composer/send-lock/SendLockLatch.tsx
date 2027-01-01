/**
 * The send lock drawn as a padlock: the send button is the lock's body and a
 * shackle sits on top of it. A click on the shackle latches it down onto the
 * button (locked; Enter adds a line) or lifts it. While open it stays faint
 * until the send area is hovered or focused.
 *
 * Holding Shift alone in the composer previews the latch: Shift+Enter adds a
 * line instead of sending, so the lock shows it. The preview waits a beat and
 * any other key cancels it, so typing capitals doesn't flicker the shackle.
 * It is only shown, never kept; it lives in this component and reaches the
 * arrow through context, so the composer never renders again for it.
 */
import {
  createContext,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  type RefObject,
  use,
  useEffect,
  useRef,
  useState,
} from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import { bindingsFor, matchesKeybinding } from '@/lib/keybindings/registry'
import { useSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import type { SendLock } from './use-send-lock'

// Left leg, arc, right leg. Open: the right leg stops short of the body.
const CLOSED_SHACKLE = 'M4.5 15V7.5a5.5 5.5 0 0 1 11 0V15'
const OPEN_SHACKLE = 'M4.5 15V7.5a5.5 5.5 0 0 1 11 0V10'

/** True while the arrow inside a latch is struck through. */
const StruckContext = createContext(false)

export const SHIFT_PREVIEW_DELAY_MS = 200
export const LONG_PRESS_MS = 500

const composerAround = (anchor: RefObject<HTMLElement | null>) =>
  anchor.current?.closest<HTMLElement>('.composer-shell')

/** Shift held alone while the focus is in the composer around `anchor`. */
function useShiftHeld(
  anchor: RefObject<HTMLElement | null>,
  enabled: boolean,
): boolean {
  const [held, setHeld] = useState(false)
  useEffect(() => {
    const root = composerAround(anchor)
    if (!root || !enabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    const release = () => {
      clearTimeout(timer)
      setHeld(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      const shiftAlone =
        event.key === 'Shift' &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey
      if (!shiftAlone) return release()
      if (event.repeat) return
      clearTimeout(timer)
      timer = setTimeout(() => setHeld(true), SHIFT_PREVIEW_DELAY_MS)
    }
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.key === 'Shift') release()
    }
    const onFocusOut = (event: FocusEvent) => {
      if (!root.contains(event.relatedTarget as Node | null)) release()
    }
    // Captured: the editor stops some keys, and each of them ends the preview.
    root.addEventListener('keydown', onKeyDown, true)
    root.addEventListener('keyup', onKeyUp, true)
    root.addEventListener('focusout', onFocusOut)
    window.addEventListener('blur', release)
    document.addEventListener('visibilitychange', release)
    return () => {
      release()
      root.removeEventListener('keydown', onKeyDown, true)
      root.removeEventListener('keyup', onKeyUp, true)
      root.removeEventListener('focusout', onFocusOut)
      window.removeEventListener('blur', release)
      document.removeEventListener('visibilitychange', release)
    }
  }, [anchor, enabled])
  return held
}

/**
 * A finger or a pen that rests on the send button turns the lock too: the
 * shackle is a small target. A press that long never sends as well, whether it
 * turned the lock or slid a little.
 */
function useLongPress(toggle: () => void, enabled: boolean) {
  const press = useRef({ x: 0, y: 0, at: 0, rests: false })
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const wasLong = useRef(false)
  const cancel = () => {
    clearTimeout(timer.current)
    press.current.rests = false
  }
  useEffect(() => () => clearTimeout(timer.current), [])
  const turn = () => {
    cancel()
    wasLong.current = true
    toggle()
  }
  if (!enabled) return {}
  return {
    onPointerDown: (event: PointerEvent) => {
      wasLong.current = false
      cancel()
      if (event.pointerType === 'mouse') return
      const { clientX: x, clientY: y, timeStamp: at } = event
      press.current = { x, y, at, rests: true }
      timer.current = setTimeout(turn, LONG_PRESS_MS)
    },
    onPointerMove: (event: PointerEvent) => {
      const { x, y } = press.current
      // A finger that scrolls is not resting.
      if (Math.hypot(event.clientX - x, event.clientY - y) > 10) cancel()
    },
    onPointerUp: (event: PointerEvent) => {
      if (event.pointerType === 'mouse') return
      const { at, rests } = press.current
      if (event.timeStamp - at < LONG_PRESS_MS) return cancel()
      wasLong.current = true
      // A busy page can hear of the end before its timer runs.
      if (rests) turn()
    },
    onPointerCancel: cancel,
    onClickCapture: (event: MouseEvent) => {
      if (!wasLong.current) return
      wasLong.current = false
      // Not the end of that press but a key or a screen reader: a button that
      // was locked under the finger never got its click.
      if (event.detail === 0) return
      event.preventDefault()
      event.stopPropagation()
    },
    // The browser's own long press: a menu, or a selection.
    onContextMenu: (event: MouseEvent) => {
      if (wasLong.current) event.preventDefault()
    },
  }
}

/** The lock's shortcut, while the focus is in this composer. */
function useLockShortcut(
  anchor: RefObject<HTMLElement | null>,
  shackle: RefObject<HTMLElement | null>,
  toggle: () => void,
): void {
  useEffect(() => {
    const root = composerAround(anchor)
    if (!root) return
    const onKeyDown = (event: KeyboardEvent) => {
      // Ctrl+L is a key of the Japanese input method as well.
      if (event.isComposing || event.keyCode === 229) return
      if (!matchesKeybinding('composer.toggleSendLock', event)) return
      event.preventDefault()
      // Not only for the page: the old composer mounts a second, hidden lock.
      event.stopImmediatePropagation()
      if (event.repeat) return
      // A locked send button is disabled and hears no key any more.
      if (anchor.current?.contains(document.activeElement))
        shackle.current?.focus()
      toggle()
    }
    root.addEventListener('keydown', onKeyDown, true)
    return () => root.removeEventListener('keydown', onKeyDown, true)
  }, [anchor, shackle, toggle])
}

/**
 * The send button as a padlock. Without a `lock` it is the button alone. It
 * stays around the button when that is Stop, so that what is queued next can
 * be locked first, and the button keeps the focus as it changes.
 */
export function SendLockLatch({
  lock,
  sends = true,
  children,
}: {
  lock: SendLock | undefined
  /** False while the button does something else: a long press is no lock then. */
  sends?: boolean
  children: ReactNode
}) {
  return lock ? (
    <Latch lock={lock} sends={sends}>
      {children}
    </Latch>
  ) : (
    children
  )
}

/** What a screen reader hears when it turns, wherever the focus is. */
function useSpokenLock(on: boolean): string {
  const [shown, setShown] = useState(on)
  const [words, setWords] = useState('')
  if (shown !== on) {
    setShown(on)
    setWords(
      on ? 'Sending is locked. Enter adds a line.' : 'Sending is unlocked.',
    )
  }
  return words
}

function Latch({
  lock,
  sends,
  children,
}: {
  lock: SendLock
  sends: boolean
  children: ReactNode
}) {
  const { on, toggle } = lock
  const anchorRef = useRef<HTMLSpanElement>(null)
  const shackleRef = useRef<HTMLButtonElement>(null)
  const words = useSpokenLock(on)
  // With Shift+Enter as the send key, Shift is on the way to sending.
  const previews = useSendKey() !== 'shift-enter'
  const latched = useShiftHeld(anchorRef, previews) || on
  useLockShortcut(anchorRef, shackleRef, toggle)
  const longPress = useLongPress(toggle, sends)
  const platform = shortcutPlatform()
  const keys = formatBinding(
    bindingsFor('composer.toggleSendLock', platform)[0] ?? '',
    platform,
  ).join(platform === 'mac' ? '' : '+')

  return (
    <span
      ref={anchorRef}
      data-send-lock={latched ? 'closed' : 'open'}
      className="group/send-lock relative inline-flex shrink-0 pointer-coarse:select-none"
      {...longPress}
    >
      <Tooltip>
        <TooltipTrigger
          render={
            <Pressable
              ref={shackleRef}
              aria-pressed={on}
              aria-label="Lock sending"
              // The caret stays where the person writes.
              onPointerDown={(event) => event.preventDefault()}
              onClick={toggle}
              className={cn(
                // On top: on a touch screen the send button takes taps a little
                // beyond its edge, and one meant for the shackle would send.
                'absolute bottom-full left-1/2 z-10 -mb-1.5 h-4 w-5 -translate-x-1/2 rounded-t-full',
                // Wider for a finger, but not up into the text: a tap at the end
                // of a line sets the caret.
                'pointer-coarse:before:absolute pointer-coarse:before:-inset-x-3 pointer-coarse:before:-top-2 pointer-coarse:before:bottom-0',
                latched
                  ? 'text-ink'
                  : 'text-ink-faint opacity-40 group-focus-within/send-lock:opacity-100 group-hover/send-lock:opacity-100 hover:text-ink',
              )}
            />
          }
        >
          {/* The legs end at the button's edge: a dimmed button, or an empty
              one without a fill, would show them. */}
          <span className="absolute inset-x-0 -top-1 bottom-1.25 overflow-hidden">
            <svg
              width="20"
              height="16"
              viewBox="0 0 20 16"
              fill="none"
              aria-hidden="true"
              className={cn(
                'mt-1 transition-transform duration-150 motion-reduce:transition-none',
                latched ? 'translate-y-0' : '-translate-y-1',
              )}
            >
              <path
                d={latched ? CLOSED_SHACKLE : OPEN_SHACKLE}
                stroke="currentColor"
                strokeWidth="1.8"
                strokeLinecap="round"
              />
            </svg>
          </span>
        </TooltipTrigger>
        <TooltipContent>
          {on
            ? `Unlock sending · ${keys}`
            : `Lock sending: Enter adds a line until you unlock · ${keys}`}
        </TooltipContent>
      </Tooltip>
      <span role="status" className="sr-only">
        {words}
      </span>
      <StruckContext value={latched}>{children}</StruckContext>
    </span>
  )
}

/** In the send button, over its arrow: a strike while the latch is closed. */
export function SendLockStrike() {
  if (!use(StruckContext)) return null
  return (
    <svg
      viewBox="0 0 14 14"
      fill="none"
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 m-auto size-4"
    >
      <path
        d="M2.5 11.5L11.5 2.5"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
    </svg>
  )
}
