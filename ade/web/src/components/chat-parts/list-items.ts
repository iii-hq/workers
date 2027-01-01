import { hideSideChats } from '@/lib/chat-aside'
import { type RowActivity, rowActivity } from '@/lib/chat-row-activity'
import type { Conversation } from '@/types/chat'
import type { ChatListItem } from '@/types/injectable-ui'

const STATES: Record<RowActivity, ChatListItem['state']> = {
  thinking: 'working',
  functions: 'working',
  preparing: 'working',
  pending: 'working',
  compacting: 'working',
  stopping: 'working',
  question: 'needs-you',
  observer: 'waiting',
  error: 'failed',
  finished: 'finished',
  stopped: 'idle',
  inactive: 'idle',
  idle: 'idle',
}

/**
 * What a list part gets of each chat: what a list needs and no message. A
 * chat that didn't change keeps its object, and the array too when none did,
 * so a reply being written redraws no list. For that a chat at work keeps the
 * time it had when it started: every word would move it otherwise.
 */
export function createListItems() {
  let last: readonly ChatListItem[] = []
  let started: ReadonlyMap<string, number> = new Map()
  return (
    conversations: readonly Conversation[],
    of: {
      unseen: ReadonlySet<string> | undefined
      pinned: ReadonlySet<string>
      archived: ReadonlySet<string>
      waiting: ReadonlySet<string>
    },
  ): readonly ChatListItem[] => {
    const before = new Map(last.map((item) => [item.id, item]))
    const working = new Map<string, number>()
    const next = hideSideChats(conversations.filter((c) => !c.draft)).map(
      (c): ChatListItem => {
        const old = before.get(c.id)
        const state = of.waiting.has(c.id)
          ? 'needs-you'
          : STATES[rowActivity(c, { finishedUnseen: of.unseen?.has(c.id) })]
        let updatedAt = c.updatedAt
        // By what it does itself: one that needs the person can go on writing.
        if (c.status === 'working') {
          updatedAt = started.get(c.id) ?? updatedAt
          working.set(c.id, updatedAt)
        }
        const item: ChatListItem = {
          id: c.id,
          title: c.title,
          state,
          kind: c.kind ?? 'user',
          parentId: c.parentId ?? null,
          projectId: c.projectId ?? null,
          folder: c.workingDir ?? null,
          createdAt: c.createdAt,
          updatedAt,
          pinned: of.pinned.has(c.id),
          archived: of.archived.has(c.id),
        }
        return old && same(old, item) ? old : item
      },
    )
    started = working
    if (
      next.length !== last.length ||
      next.some((item, index) => item !== last[index])
    )
      last = next
    return last
  }
}

function same(a: ChatListItem, b: ChatListItem): boolean {
  return (Object.keys(b) as (keyof ChatListItem)[]).every(
    (key) => a[key] === b[key],
  )
}
