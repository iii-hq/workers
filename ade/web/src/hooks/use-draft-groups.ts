import { useCallback, useEffect, useMemo, useState } from 'react'
import { type ChatGroup, groupErrorText, isGroupGone } from '@/lib/chat-groups'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'
import type { ChatGrouping } from './use-chat-grouping'

export interface DraftGroups {
  /** The group each new chat joins with its first message. */
  of: ReadonlyMap<string, ChatGroup>
  /** Let a new chat join `group` once it is sent, or none any more. */
  set: (id: string, group: ChatGroup | undefined) => void
}

export const NO_DRAFT_GROUPS: DraftGroups = { of: new Map(), set: () => {} }

/**
 * "New chat in group": the chat joins when its session is there, so one that
 * is never sent leaves nothing behind. Only this page knows of it until then.
 */
export function useDraftGroups(
  conversations: readonly Conversation[],
  assign: ChatGrouping['assign'],
): DraftGroups {
  const [of, setOf] = useState<DraftGroups['of']>(() => new Map())
  const set = useCallback(
    (id: string, group: ChatGroup | undefined) =>
      setOf((now) => {
        if (now.get(id) === group) return now
        const next = new Map(now)
        if (group) next.set(id, group)
        else next.delete(id)
        return next
      }),
    [],
  )
  useEffect(() => {
    if (of.size === 0) return
    for (const { id, draft } of conversations) {
      const group = draft ? undefined : of.get(id)
      if (!group) continue
      set(id, undefined)
      void assign([id], group).then(({ error }) => {
        if (error !== undefined)
          tellListFailure(
            isGroupGone(error)
              ? `The new chat is in no group: “${group.name}” ended before it was sent.`
              : `The new chat did not join “${group.name}”: ${groupErrorText(error)}`,
          )
      })
    }
  }, [conversations, of, assign, set])
  return useMemo(() => ({ of, set }), [of, set])
}
