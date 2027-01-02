/**
 * After T3 Code (`ThreadSwipeActions` of apps/mobile/src/features/home/
 * thread-swipe-actions.tsx at 12de944f25). Copyright (c) 2026 T3 Tools Inc.,
 * MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's row, menu, icons and tokens, and the list's
 * own actions.
 */
import {
  Archive,
  ArchiveRestore,
  BellRing,
  Clock,
  Pin,
  PinOff,
} from '@iii-workers/icons'
import {
  type ComponentProps,
  type CSSProperties,
  type ReactNode,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { SnoozeMenuItems } from '@/components/chat/SnoozeMenu'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import {
  type RowSwipeAction,
  type RowSwipeState,
  rowSwipeButtons,
  useRowSwipes,
} from '@/lib/row-swipes'
import { useRowSwipe } from './use-row-swipe'
import './row-swipe.css'

const LOOK = {
  archive: { label: 'Archive', Icon: Archive },
  unarchive: { label: 'Unarchive', Icon: ArchiveRestore },
  snooze: { label: 'Snooze', Icon: Clock },
  wake: { label: 'Wake', Icon: BellRing },
  pin: { label: 'Pin', Icon: Pin },
  unpin: { label: 'Unpin', Icon: PinOff },
} as const

/** The row leaves its place with these. */
const LEAVES: readonly RowSwipeAction[] = ['archive', 'unarchive', 'wake']

interface SwipeableRowProps {
  title: string
  chat: RowSwipeState
  /** What the row's own menu does. */
  onArchive: (archived: boolean) => void
  onPin: (pinned: boolean) => void
  onSnooze: (to: { until?: number }, keyboard: boolean) => void
  onWake: () => void
  children: ReactNode
}

/**
 * A chat's row under a finger: to the left are the buttons chosen in Settings,
 * and a long swipe runs the first. They do what the row's menu does, which
 * stays the way there for a keyboard and a screen reader.
 */
export function SwipeableRow({
  title,
  chat,
  onArchive,
  onPin,
  onSnooze,
  onWake,
  children,
}: SwipeableRowProps) {
  const { full, second } = rowSwipeButtons(useRowSwipes(), chat)
  const [menuOpen, setMenuOpen] = useState(false)
  const count = (full ? 1 : 0) + (second ? 1 : 0)

  const act = (action: RowSwipeAction) => {
    if (action === 'archive') onArchive(true)
    else if (action === 'unarchive') onArchive(false)
    else if (action === 'wake') onWake()
    else onPin(action === 'pin')
  }
  const run = (action: RowSwipeAction, button: 'first' | 'second') => {
    // Its second tap would take the first one back.
    if (action !== 'snooze' && swipe.isClosing()) return
    if (action === 'snooze') {
      swipe.open()
      setMenuOpen(true)
    } else if (LEAVES.includes(action)) {
      swipe.away(() => {
        // Nothing, if the row says by now that it was done elsewhere.
        const { offered, act } = latest.current
        if (offered.includes(action)) act(action)
      }, button)
    } else {
      swipe.close()
      act(action)
    }
  }
  const latest = useRef({ offered: [full, second], act })
  latest.current = { offered: [full, second], act }

  const swipe = useRowSwipe({
    buttons: count,
    onFull: full ? () => run(full, 'first') : undefined,
    held: menuOpen,
  })
  /* It has other buttons now: put away, back again, or at work. */
  const { shown, close, forget } = swipe
  const isLeaving = useRef(swipe.isLeaving)
  const offered = `${full} ${second}`
  const lastOffered = useRef(offered)
  useLayoutEffect(() => {
    if (lastOffered.current === offered) return
    lastOffered.current = offered
    // Whoever is choosing a time goes on; the row closes with the menu.
    if (menuOpen && offered.includes('snooze')) return
    // A finger that rests on it came for what was there.
    if (!shown) return forget()
    // One that leaves does what it left for, and comes back by itself.
    if (isLeaving.current()) return
    setMenuOpen(false)
    close()
  }, [offered, menuOpen, shown, close, forget])

  const button = (action: RowSwipeAction | null, first: boolean) => {
    if (!action) return null
    const props = { title, action, full: first }
    if (action !== 'snooze')
      return (
        <SwipeButton
          {...props}
          onClick={() => run(action, first ? 'first' : 'second')}
        />
      )
    return (
      <DropdownMenu
        open={menuOpen}
        onOpenChange={(open) => {
          setMenuOpen(open)
          // It may have been closing.
          if (open) swipe.open()
          else close()
        }}
      >
        <DropdownMenuTrigger render={<SwipeButton {...props} />} />
        <ChatMenuContent align="end" sideOffset={6} className="min-w-48">
          <SnoozeMenuItems onSnooze={onSnooze} />
        </ChatMenuContent>
      </DropdownMenu>
    )
  }

  return (
    <div
      ref={swipe.rowRef}
      className="row-swipe"
      data-swipes={count > 0 || undefined}
      style={{ '--row-swipe-buttons': count } as CSSProperties}
      {...swipe.swipeProps}
    >
      <div className="row-swipe__row">{children}</div>
      {shown ? (
        <div data-row-actions="" className="row-swipe__actions">
          <div className="row-swipe__buttons">
            {button(full, true)}
            {button(second, false)}
          </div>
        </div>
      ) : null}
    </div>
  )
}

function SwipeButton({
  title,
  action,
  full,
  ...props
}: ComponentProps<typeof Pressable> & {
  title: string
  action: RowSwipeAction
  full: boolean
}) {
  const { label, Icon } = LOOK[action]
  return (
    <Pressable
      {...props}
      className="row-swipe__button"
      data-full={full || undefined}
      aria-label={`${label.toLowerCase()} ${title}`}
    >
      <span className="row-swipe__pill">
        <Icon aria-hidden />
      </span>
      {label}
    </Pressable>
  )
}
