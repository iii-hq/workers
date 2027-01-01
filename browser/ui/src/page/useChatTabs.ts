import { usePaneState } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { BrowserSessionInfo } from '../lib/browser'
import type { ChatPaths } from '../lib/chat-paths'
import {
  backTo,
  type ChatPick,
  type ChatTab,
  type ChatTabs,
  chatTabs,
  choose,
  heldTab,
  neighbourOf,
  NO_PICK,
  type PendingTab,
  pickOf,
  readPicks,
  showAllTabs,
  UNKNOWN_CHAT,
  withParts,
  withPick,
} from './chat-tabs'

export interface ChatTabsState extends ChatTabs<ChatTab> {
  /** Go to a tab, which the list may not have yet. */
  select: (sessionId: string) => void
  /** Go to a tab this page just opened. */
  selectOpened: (sessionId: string) => void
  /** A tab is being closed: if it is on screen, its neighbour takes over. What
   * it returns is for a close that failed: the tab is there still. */
  leave: (sessionId: string) => () => void
  /** Show every tab, or go back to the chat's own. */
  showAll: (all: boolean) => void
}

/** What is stored now: two pages of one workspace tab, each beside its own
 * chat, share the key and must keep each other's picks. */
function storedNow(key: string, fallback: unknown): unknown {
  try {
    const raw = window.localStorage.getItem(key)
    return raw === null ? fallback : JSON.parse(raw)
  } catch {
    return fallback
  }
}

const NONE: ReadonlySet<string> = new Set()

/**
 * The strip and the selection of one page, remembered per conversation across
 * chat switches and reloads (`chat-tabs.ts` has the rules). `chat` is whose
 * tabs are the page's own, `paths` what the other chats are part of. A tab in
 * `waitingIds` waits for a person and may be picked before the list has it.
 */
export function useChatTabs(
  listed: BrowserSessionInfo[],
  chat: string | null,
  paths: ChatPaths,
  tabId: string,
  waitingIds: ReadonlySet<string> = NONE,
): ChatTabsState {
  const tabs = useMemo(() => withParts<ChatTab>(listed, chat, paths), [listed, chat, paths])
  const key = `browser-ui:${tabId || 'page'}:tab`
  const [stored, setStored] = usePaneState<unknown>(key, null)
  // Picked before the chat was known: not stored, and the chat's once it is.
  const [early, setEarly] = useState<ChatPick>(NO_PICK)
  const [pending, setPending] = useState<PendingTab | null>(null)
  const [closing, setClosing] = useState<string | null>(null)
  useEffect(() => {
    if (pending && tabs.some((tab) => tab.session_id === pending.id)) setPending(null)
  }, [pending, tabs])

  // Another page may have picked for the chat that comes on screen here.
  const readFor = useRef(chat)
  useLayoutEffect(() => {
    if (readFor.current === chat) return
    readFor.current = chat
    setStored((prev: unknown) => storedNow(key, prev))
  }, [chat, key, setStored])

  const known = chat !== UNKNOWN_CHAT
  const store = useCallback(
    (change: (pick: ChatPick) => ChatPick) =>
      setStored((prev: unknown) => {
        const mine = pickOf(readPicks(prev), chat)
        return withPick(readPicks(storedNow(key, prev)), chat, change(mine))
      }),
    [chat, key, setStored],
  )
  const update = known ? store : setEarly
  useEffect(() => {
    if (!known || early === NO_PICK) return
    if (early.tab !== null) store((pick) => ({ ...early, own: pick.own }))
    setEarly(NO_PICK)
  }, [known, early, store])

  const select = useCallback(
    (sessionId: string) => {
      const isListed = listed.some((tab) => tab.session_id === sessionId)
      setPending(isListed ? null : { id: sessionId, known: listed })
      update((pick) => choose(pick, sessionId, tabs, chat))
    },
    [update, listed, tabs, chat],
  )
  const selectOpened = useCallback(
    (sessionId: string) => {
      setPending({ id: sessionId })
      update((pick) => choose(pick, sessionId, tabs, chat))
    },
    [update, tabs, chat],
  )
  const showAll = useCallback(
    (all: boolean) => update((pick) => showAllTabs(pick, all, tabs, chat)),
    [update, tabs, chat],
  )

  const view = useMemo(() => {
    const pick =
      !known || early.tab !== null ? early : pickOf(readPicks(stored), chat)
    const asks = pick.tab !== null && waitingIds.has(pick.tab)
    const held = asks ? pick.tab : heldTab(pending, listed)
    return chatTabs(tabs, chat, pick, held, closing)
  }, [listed, tabs, chat, known, early, stored, pending, closing, waitingIds])
  const { strip, selectedId } = view
  const leave = useCallback(
    (sessionId: string) => {
      setClosing(sessionId)
      const open = () => setClosing((now) => (now === sessionId ? null : now))
      if (sessionId !== selectedId) return open
      const next = neighbourOf(strip, sessionId, chat)
      update((pick) => choose(pick, next, tabs, chat))
      return () => {
        open()
        update((pick) => backTo(pick, sessionId, next, tabs, chat))
      }
    },
    [update, strip, selectedId, tabs, chat],
  )
  return { ...view, select, selectOpened, leave, showAll }
}
