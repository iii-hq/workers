import {
  createContext,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
} from 'react'
import type { DraftSync } from '@/hooks/lib/draft-sync'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { ChatPlace } from '@/lib/chat-places'
import { chatWindowSession } from '@/lib/chat-window-identity'
import { hasUnsavedWork, nothingUnderWay } from '@/lib/chat-window-leaving'
import {
  becomeWindow,
  type ChatWindowTarget,
  takeTargetAfterReload,
} from '@/lib/chat-window-target'
import { ChatWindows } from '@/lib/chat-windows'
import { bootEngineId } from '@/lib/engine-storage'
import { requestChatMessageFocus } from '@/lib/trace-links'
import type { Conversation } from '@/types/chat'

/** A phone held sideways, or a small tablet: no windows to put beside each other. */
const TOUCH_NARROW_QUERY = '(hover: none) and (max-width: 1023px)'

const ChatWindowsContext = createContext<ChatWindows | null>(null)

/** This page's chat windows, talking to the others on the same engine. */
export function createChatWindows(): ChatWindows {
  return new ChatWindows({
    own: chatWindowSession(),
    window,
    openChannel: () =>
      typeof BroadcastChannel === 'undefined'
        ? null
        : new BroadcastChannel(`iii-chat-windows:${bootEngineId()}`),
    become: (hash, next) => void becomeWindow(hash, next),
  })
}

type ChatStore = DraftSync & { openConversation: (id: string) => void }

/**
 * Joins the page to the other windows and hands them down, inside the
 * conversations provider, whose `store` holds the drafts and opens chats.
 * `onShow` places anything else another window sent here.
 */
export function ChatWindowsProvider({
  windows,
  store,
  onShow,
  children,
}: {
  windows: ChatWindows
  store: ChatStore
  onShow?: (target: Exclude<ChatWindowTarget, { kind: 'chat' }>) => void
  children: ReactNode
}) {
  const latest = useRef({ store, onShow })
  useEffect(() => {
    latest.current = { store, onShow }
  })
  useEffect(() => {
    const show = (target: ChatWindowTarget) => {
      if (target.kind !== 'chat') return latest.current.onShow?.(target)
      const { id, entryId } = target
      if (entryId) requestChatMessageFocus({ sessionId: id, entryId })
      latest.current.store.openConversation(id)
    }
    const stop = windows.start({
      show,
      connectDrafts: (tell, read) =>
        latest.current.store.connectDrafts(tell, read),
      heardDraft: (news) => latest.current.store.heardDraft(news),
      readDraft: (id) => latest.current.store.readDraft(id),
      leaveDrafts: () => latest.current.store.leaveDrafts(),
      hasUnsavedWork,
      nothingUnderWay,
    })
    // This page was a chat's window a moment ago and went on as the main one.
    if (windows.own === null) {
      const next = takeTargetAfterReload()
      if (next) show(next)
    }
    return stop
  }, [windows])
  return (
    <ChatWindowsContext.Provider value={windows}>
      {children}
    </ChatWindowsContext.Provider>
  )
}

/** `null` outside the workspace (a worker page alone, a story). */
export function useChatWindows(): ChatWindows | null {
  return useContext(ChatWindowsContext)
}

const nothing = () => () => {}

/** Where the chat is, seen from this window. */
export function useChatPlace(id: string | undefined): ChatPlace {
  const windows = useChatWindows()
  return useSyncExternalStore(
    windows?.subscribe ?? nothing,
    () => (windows && id ? windows.place(id) : 'here'),
    () => 'here',
  )
}

/** What to know about a chat that is not here. */
export function useChatPlaceNote(id: string): string | null {
  const windows = useChatWindows()
  return useSyncExternalStore(
    windows?.subscribe ?? nothing,
    () => windows?.note(id) ?? null,
    () => null,
  )
}

/** Somebody asked for this chat to be here; it didn't come back by itself. */
export function useChatWasCalled(id: string): boolean {
  const windows = useChatWindows()
  return useSyncExternalStore(
    windows?.subscribe ?? nothing,
    () => windows?.wasCalled(id) ?? false,
    () => false,
  )
}

/**
 * Whether a composer that comes up now may take the caret. Not in a chat that
 * came back by itself: the person may be typing in another one.
 */
export const ComposerMayFocus = createContext(true)

export function useChatWindowNotice(windows: ChatWindows): string | null {
  return useSyncExternalStore(
    windows.subscribe,
    () => windows.notice,
    () => null,
  )
}

export function useChatWindowLeft(windows: ChatWindows): boolean {
  return useSyncExternalStore(
    windows.subscribe,
    () => windows.left,
    () => false,
  )
}

export interface ChatWindowEntry {
  label: string
  disabled?: boolean
  /** Why it is greyed out. */
  hint?: string
  run: () => void
}

/**
 * The menu entry that moves a chat between windows, or `null` where there is
 * none: on a phone, and in a browser whose windows can't talk to each other.
 */
export function useChatWindowEntry(
  conversation: Pick<Conversation, 'id' | 'draft'> | null,
): ChatWindowEntry | null {
  const windows = useChatWindows()
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const touchNarrow = useMediaQuery(TOUCH_NARROW_QUERY)
  const small = phone || touchNarrow
  const id = conversation?.id
  const unsent = conversation?.draft === true
  // The same entry until something about it changes: menus and the palette
  // build their rows from it.
  return useMemo(() => {
    if (!windows || id === undefined) return null
    // Also on a phone: it is the way out of an address opened there.
    if (id === windows.own)
      return {
        label: 'Return to main window',
        run: () => void windows.returnToMain(),
      }
    if (small || typeof BroadcastChannel === 'undefined') return null
    return {
      label: 'Open in its own window',
      ...(unsent ? { disabled: true, hint: 'Send a message first' } : {}),
      run: () => windows.open(id),
    }
  }, [windows, id, unsent, small])
}
