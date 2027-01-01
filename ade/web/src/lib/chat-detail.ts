import { useSyncExternalStore } from 'react'

/**
 * How much of the agent's work a chat shows:
 *
 *   - `all`: every call, thought and progress note, for good.
 *   - `fold`: the same while the agent works; a finished turn stands behind one
 *     line (`components/chat/turn-folds.ts`). It does at the levels below, too.
 *   - `hide-successful`: calls that went well go; the rest stays.
 *   - `hide-all`: every call goes, running ones too.
 *   - `zen`: only what the person wrote and the reply to it.
 *
 * What needs the person shows at every level, and what went wrong until the
 * turn is over (`components/chat/detail-level.ts`). Per browser, like the send key.
 */
export type ChatDetail = 'all' | 'fold' | 'hide-successful' | 'hide-all' | 'zen'

export const DEFAULT_CHAT_DETAIL: ChatDetail = 'fold'

/** Whether a level leaves something out while the agent works. */
export const leavesOut = (detail: ChatDetail) =>
  detail !== 'all' && detail !== 'fold'

export const CHAT_DETAIL_OPTIONS: readonly {
  value: ChatDetail
  label: string
  description: string
}[] = [
  {
    value: 'all',
    label: 'Show all',
    description:
      'Every function call, thought and note, also of finished turns.',
  },
  {
    value: 'fold',
    label: 'Fold finished turns',
    description:
      'Once the agent is done, the way to its answer stands behind one line.',
  },
  {
    value: 'hide-successful',
    label: 'Hide successful',
    description: 'Calls that succeeded are hidden.',
  },
  {
    value: 'hide-all',
    label: 'Hide all',
    description: 'Function calls are hidden, running ones too.',
  },
  {
    value: 'zen',
    label: 'Zen',
    description: 'Only your messages and the final reply.',
  },
]

const KEY = 'iii-chat-detail'
const CHANGE_EVENT = 'iii:chat-detail'

/** The choice while storage is blocked: it lasts as long as the page. */
let unsaved: ChatDetail | null = null

export function loadChatDetail(): ChatDetail {
  if (unsaved) return unsaved
  try {
    const stored = localStorage.getItem(KEY)
    return (
      CHAT_DETAIL_OPTIONS.find((option) => option.value === stored)?.value ??
      DEFAULT_CHAT_DETAIL
    )
  } catch {
    return DEFAULT_CHAT_DETAIL
  }
}

export function saveChatDetail(detail: ChatDetail): void {
  try {
    localStorage.setItem(KEY, detail)
    unsaved = null
  } catch {
    unsaved = detail
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useChatDetail(): ChatDetail {
  return useSyncExternalStore(
    subscribe,
    loadChatDetail,
    () => DEFAULT_CHAT_DETAIL,
  )
}
