/**
 * From T3 Code (`ThreadSwipePreferences`, `changeThreadSwipe` and
 * `resolveThreadSwipeButtons` of packages/client-runtime/src/state/
 * threadListV2.ts at 12de944f25). Copyright (c) 2026 T3 Tools Inc., MIT: see
 * ade/NOTICE.
 *
 * Changed for iii: archive where T3 settles, no copy and mark unread, and kept
 * per browser, as the row's layout is.
 */
import { browserListState } from '@/lib/browser-list-state'

export const ROW_SWIPES = ['archive', 'snooze', 'pin'] as const

export type RowSwipe = (typeof ROW_SWIPES)[number]

/** What a swipe on a chat's row does: all the way, and by its second button. */
export interface RowSwipes {
  readonly full: RowSwipe
  readonly second: RowSwipe
}

export const DEFAULT_ROW_SWIPES: RowSwipes = {
  full: 'archive',
  second: 'snooze',
}

export const ROW_SWIPES_KEY = 'iii-chat-row-swipes'

const isRowSwipe = (value: unknown): value is RowSwipe =>
  ROW_SWIPES.some((swipe) => swipe === value)

function load(): RowSwipes {
  try {
    const { full, second } = JSON.parse(
      localStorage.getItem(ROW_SWIPES_KEY) ?? '{}',
    ) as Partial<Record<keyof RowSwipes, unknown>>
    if (isRowSwipe(full) && isRowSwipe(second) && full !== second)
      return { full, second }
  } catch {
    /* Not ours, or no store: the default. */
  }
  return DEFAULT_ROW_SWIPES
}

function save(swipes: RowSwipes): void {
  try {
    localStorage.setItem(ROW_SWIPES_KEY, JSON.stringify(swipes))
  } catch {
    /* Private mode or a full store: it lasts as long as the page. */
  }
}

const rowSwipes = browserListState(ROW_SWIPES_KEY, load, save)

/** This browser's swipes, live: for the chat list and for Settings. */
export const useRowSwipes = rowSwipes.use

/** Choose one. The two stay different: the other takes the place of this one. */
export function changeRowSwipe(slot: keyof RowSwipes, swipe: RowSwipe): void {
  rowSwipes.update((now) => {
    if (now[slot] === swipe) return now
    const other = slot === 'full' ? 'second' : 'full'
    const next = { ...now, [slot]: swipe }
    return now[other] === swipe ? { ...next, [other]: now[slot] } : next
  })
}

/** What can be done with this chat now. */
export interface RowSwipeState {
  archived: boolean
  asleep: boolean
  pinned: boolean
  canArchive: boolean
  canSnooze: boolean
  canWake: boolean
  canPin: boolean
}

export type RowSwipeAction =
  | 'archive'
  | 'unarchive'
  | 'snooze'
  | 'wake'
  | 'pin'
  | 'unpin'

/**
 * The buttons behind a chat's row. A chat that was put away has only the way
 * back. Without a first one, the second is there to tap and a long swipe does
 * nothing.
 */
export function rowSwipeButtons(
  swipes: RowSwipes,
  chat: RowSwipeState,
): { full: RowSwipeAction | null; second: RowSwipeAction | null } {
  if (chat.archived)
    return { full: chat.canArchive ? 'unarchive' : null, second: null }
  if (chat.asleep) return { full: chat.canWake ? 'wake' : null, second: null }
  const now = (swipe: RowSwipe): RowSwipeAction | null => {
    if (swipe === 'archive') return chat.canArchive ? 'archive' : null
    if (swipe === 'snooze') return chat.canSnooze ? 'snooze' : null
    if (!chat.canPin) return null
    return chat.pinned ? 'unpin' : 'pin'
  }
  return { full: now(swipes.full), second: now(swipes.second) }
}
