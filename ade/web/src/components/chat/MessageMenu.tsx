import { Ellipsis } from '@iii-workers/icons'
import {
  createContext,
  type ReactNode,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import {
  DropdownMenu,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { UserMessage } from '@/types/chat'

/**
 * What the chat around a transcript can do with its messages. Absent (a
 * story, a read-only transcript), the messages don't offer it.
 */
export interface MessageActions {
  /** Put a sent message back in the composer, to change it and send it again. */
  edit?: (message: UserMessage) => void
  /** Run the failed last turn again; only its own failure offers it. */
  retry?: { failureId: string; run: () => Promise<void> }
}

export const MessageActionsContext = createContext<MessageActions>({})

export function useMessageActions(): MessageActions {
  return useContext(MessageActionsContext)
}

/** How long a finger rests on a message before its actions open. */
const LONG_PRESS_MS = 450
/** A finger that moved this far is scrolling, not resting. */
const LONG_PRESS_SLOP_PX = 10
/** What keeps its own long press: a link's or a picture's menu, a control. */
const OWN_PRESS =
  'a[href], button, input, textarea, select, summary, img, video, [role="button"], [contenteditable="true"], [data-selecting], [data-slot$="-content"]'

/**
 * A long press with a finger (a mouse has the buttons). The release that
 * follows must not also land on what opened under the finger, so it is
 * swallowed.
 */
export function useLongPress(onLongPress: (() => void) | undefined) {
  const press = useRef<{ x: number; y: number; timer: number } | null>(null)
  const fired = useRef(false)
  const handler = useRef(onLongPress)
  handler.current = onLongPress
  const cancel = useCallback(() => {
    if (press.current) window.clearTimeout(press.current.timer)
    press.current = null
  }, [])
  useEffect(() => cancel, [cancel])
  return useMemo(
    () => ({
      onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
        cancel()
        fired.current = false
        if (!handler.current || event.pointerType === 'mouse') return
        if (!event.isPrimary) return
        // A sheet of this message bubbles here through React, not the page.
        const target = event.target as Element
        if (!event.currentTarget.contains(target)) return
        if (target.closest(OWN_PRESS)) return
        const timer = window.setTimeout(() => {
          press.current = null
          fired.current = true
          swallowRelease()
          handler.current?.()
        }, LONG_PRESS_MS)
        press.current = { x: event.clientX, y: event.clientY, timer }
      },
      onPointerMove: (event: ReactPointerEvent<HTMLElement>) => {
        const start = press.current
        if (!start) return
        const moved = Math.hypot(
          event.clientX - start.x,
          event.clientY - start.y,
        )
        if (moved > LONG_PRESS_SLOP_PX) cancel()
      },
      onPointerUp: cancel,
      onPointerCancel: cancel,
      // Android asks for its own menu at the same moment.
      onContextMenu: (event: { preventDefault: () => void }) => {
        if (press.current || fired.current) event.preventDefault()
      },
    }),
    [cancel],
  )
}

/** Keep the touch that opened a menu from closing it as it lets go. */
function swallowRelease(): void {
  const stop = (event: Event) => {
    event.preventDefault()
    event.stopPropagation()
  }
  const capture = { capture: true, passive: false }
  // A click comes right after the finger lifts or not at all, and a pen
  // sends no touch events: the pointer says when this is over.
  const lifted = () =>
    window.setTimeout(() => {
      window.removeEventListener('click', stop, capture)
      window.removeEventListener('touchend', stop, capture)
      window.removeEventListener('pointerup', lifted, capture)
      window.removeEventListener('pointercancel', lifted, capture)
    }, 100)
  window.addEventListener('click', stop, capture)
  window.addEventListener('touchend', stop, capture)
  window.addEventListener('pointerup', lifted, capture)
  window.addEventListener('pointercancel', lifted, capture)
}

/**
 * The words of `root` as they read, without the Markdown behind them: what
 * selecting them all and copying would give (a code block's buttons, which
 * cannot be selected, stay out).
 */
export function readableText(root: HTMLElement | null): string {
  const selection = window.getSelection()
  if (!root || !selection) return root?.textContent ?? ''
  const owner = root.closest('[data-message-role]')
  const held = owner?.hasAttribute('data-selecting')
  owner?.setAttribute('data-selecting', '')
  selection.selectAllChildren(root)
  const text = selection.toString()
  selection.removeAllRanges()
  if (!held) owner?.removeAttribute('data-selecting')
  return text.trim()
}

/**
 * "Select text": on a phone a long press opens the actions, so the words
 * are not selectable until this asks for it. The whole message starts
 * selected; its handles shorten it. It ends with the selection.
 */
export function selectWords(root: HTMLElement | null): void {
  const owner = root?.closest('[data-message-role]')
  const selection = window.getSelection()
  if (!root || !owner || !selection) return
  owner.setAttribute('data-selecting', '')
  selection.selectAllChildren(root)
  const watch = () => {
    const now = window.getSelection()
    if (now && !now.isCollapsed && owner.contains(now.anchorNode)) return
    owner.removeAttribute('data-selecting')
    document.removeEventListener('selectionchange', watch)
  }
  document.addEventListener('selectionchange', watch)
}

export interface MessageMenuAction {
  id: string
  label: string
  icon: ReactNode
  run: () => void
  /** Wait for the menu to close, which gives focus back to its button. */
  afterClose?: boolean
  /** Only where the finger is: a mouse has a button or a selection for it. */
  touch?: boolean
  /** Starts a new group. */
  group?: boolean
}

/**
 * A message's menu: a sheet named after the message on a phone, a small menu
 * under its ⋯ elsewhere. A long press opens the same one (`open`).
 */
export function MessageMenu({
  label,
  title,
  detail,
  actions,
  open,
  onOpenChange,
  pressed,
  tooltip,
}: {
  /** The ⋯ button's accessible name. */
  label: string
  /** The phone sheet's heading, and the line under it. */
  title: string
  detail?: string
  actions: readonly MessageMenuAction[]
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Opened by a long press: the finger's actions show at any width. */
  pressed?: boolean
  tooltip: string
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const waiting = useRef<(() => void) | null>(null)
  const shown = actions.filter((action) => !action.touch || phone || pressed)
  return (
    <DropdownMenu
      open={open}
      onOpenChange={(next) => onOpenChange(next)}
      onOpenChangeComplete={(next) => {
        if (next) return
        const run = waiting.current
        waiting.current = null
        run?.()
      }}
    >
      <Tooltip>
        <TooltipTrigger
          render={
            <DropdownMenuTrigger
              render={<Pressable />}
              aria-label={label}
              data-message-action="more"
            >
              <Ellipsis className="size-4 shrink-0" aria-hidden />
            </DropdownMenuTrigger>
          }
        />
        <TooltipContent side="top">{tooltip}</TooltipContent>
      </Tooltip>
      <ChatMenuContent align="start" sideOffset={6} className="min-w-52">
        {phone ? (
          <div className="px-3 pt-1 pb-3" data-message-menu-title="">
            <div className="text-lg font-semibold text-ink">{title}</div>
            {detail ? (
              <div className="truncate text-body text-ink-faint">{detail}</div>
            ) : null}
          </div>
        ) : null}
        {shown.map((action, index) => (
          <MenuAction
            key={action.id}
            action={action}
            rule={Boolean(action.group) && index > 0}
            onRun={() => {
              if (action.afterClose) waiting.current = action.run
              else action.run()
            }}
          />
        ))}
      </ChatMenuContent>
    </DropdownMenu>
  )
}

function MenuAction({
  action,
  rule,
  onRun,
}: {
  action: MessageMenuAction
  rule: boolean
  onRun: () => void
}) {
  return (
    <>
      {rule ? <DropdownMenuSeparator /> : null}
      <ChatMenuItem data-message-menu-item={action.id} onClick={onRun}>
        {action.icon}
        {action.label}
      </ChatMenuItem>
    </>
  )
}

/** A message's menu state, with the long press that opens it on a phone. */
export function useMessageMenu(enabled = true) {
  const [state, setState] = useState({ open: false, pressed: false })
  const longPress = useLongPress(
    enabled ? () => setState({ open: true, pressed: true }) : undefined,
  )
  const onOpenChange = useCallback(
    (open: boolean) =>
      setState((current) => ({
        open,
        pressed: open ? false : current.pressed,
      })),
    [],
  )
  return { ...state, onOpenChange, longPress }
}

export type WordsRef = RefObject<HTMLDivElement | null>
