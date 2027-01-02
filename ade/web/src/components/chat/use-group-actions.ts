import { useEffect, useMemo, useRef } from 'react'
import { type ChatGrouping, NOT_THERE } from '@/hooks/use-chat-grouping'
import {
  type ChatGroup,
  type ChatGroupLook,
  chatGroupPlaces,
  chatGroupsOf,
  groupErrorText,
  isGroupChanged,
  isGroupGone,
} from '@/lib/chat-groups'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import { mintId } from '@/lib/session-id'
import { offerUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'

/** What the list does with groups, with a few seconds to take it back. */
export interface GroupActions {
  available: boolean
  /** Put a chat into a group; `error` when that didn't work. */
  join: (id: string, group: ChatGroup) => Promise<{ error?: unknown }>
  /** The same with a group that is new. */
  create: (id: string, look: ChatGroupLook) => Promise<{ error?: unknown }>
  /** `partOf`: the undo that takes this back too, and what it says. */
  leave: (
    id: string,
    keyboard?: boolean,
    partOf?: { kind: string; said: string },
  ) => void
  /** `over`: the group as the person saw it when they began. */
  edit: (over: ChatGroup, look: ChatGroupLook) => Promise<{ error?: unknown }>
  move: (id: string, targetId: string, place: 'before' | 'after') => void
  ungroup: (group: ChatGroup, keyboard?: boolean) => void
  /** Every group there is, also one with only archived chats. */
  list: () => Promise<ChatGroup[]>
}

const chats = (count: number, done: string) =>
  count === 1 ? `Chat ${done}` : `${count} chats ${done}`

const whereNow = (group: ChatGroup | undefined) =>
  group ? `it is in “${group.name}” by now` : 'it is in no group by now'

/** What one call takes. */
const AT_ONCE = 500

export function useGroupActions(
  grouping: ChatGrouping,
  conversations: readonly Conversation[],
): GroupActions {
  const latest = useRef(conversations)
  useEffect(() => {
    latest.current = conversations
  })

  return useMemo(() => {
    const known = () => chatGroupsOf(latest.current)
    const groupOf = (id: string) =>
      latest.current.find((c) => c.id === id)?.chatGroup

    /**
     * Into the group as it is now, however it looks; one that ended comes back
     * whole. Neither writes over what another device made of it.
     */
    const bringInto = async (
      ids: readonly string[],
      group: ChatGroup,
    ): Promise<{ error?: unknown }> => {
      const first = ids.slice(0, AT_ONCE)
      const join = () => {
        const now = known().find((other) => other.id === group.id)
        return grouping.assign(first, now ?? group)
      }
      const make = () => grouping.save(group, first, NOT_THERE)
      let result: { error?: unknown }
      if (known().some((other) => other.id === group.id)) {
        result = await join()
        if (isGroupGone(result.error)) result = await make()
      } else {
        result = await make()
        if (isGroupChanged(result.error)) result = await join()
      }
      for (
        let at = AT_ONCE;
        at < ids.length && result.error === undefined;
        at += AT_ONCE
      )
        result = await grouping.assign(ids.slice(at, at + AT_ONCE), group)
      return result
    }
    const notUndone = ({ error }: { error?: unknown }) => {
      if (error !== undefined)
        tellListFailure(`That could not be undone: ${groupErrorText(error)}`)
    }
    /**
     * Do it, offer the way back, and take the offer away if it fails. `to` is
     * where the chat is after it: an undo goes back only from there.
     */
    const move = async (
      id: string,
      to: string | undefined,
      kind: string,
      done: string,
      focus: boolean | undefined,
      run: () => Promise<{ error?: unknown }>,
      /** In place of `done`, for one of several steps. */
      said?: string,
    ) => {
      tellListFailure(null)
      const before = groupOf(id)
      const undo = () => {
        const chat = latest.current.find((c) => c.id === id)
        const now = chat?.chatGroup
        // Gone, or back already.
        if (!chat || now?.id === before?.id) return
        if (now?.id !== to) {
          tellStayed(chat.title, whereNow(now))
          return
        }
        void (
          before ? bringInto([id], before) : grouping.assign([id], undefined)
        ).then(notUndone)
      }
      const takeBack = offerUndo({
        kind,
        focus,
        summary: (count) => said ?? chats(count, done),
        undo,
      })
      const result = await run()
      if (result.error !== undefined) takeBack()
      return result
    }

    const actions: GroupActions = {
      available: grouping.available,
      list: grouping.list,
      join: (id, group) =>
        move(
          id,
          group.id,
          `join-group:${group.id}`,
          `added to “${group.name}”`,
          false,
          () => bringInto([id], group),
        ),
      create: (id, look) => {
        // A new group goes on top, as the engine would put it.
        const position = (known()[0]?.position ?? 1) - 1
        const group = { ...look, id: mintId('grp_'), position, revision: 0 }
        return move(
          id,
          group.id,
          `join-group:${group.id}`,
          `added to “${look.name}”`,
          false,
          () => grouping.save(group, [id], NOT_THERE),
        )
      },
      leave: (id, keyboard, partOf) =>
        void move(
          id,
          undefined,
          partOf?.kind ?? 'leave-group',
          'taken out of the group',
          keyboard,
          () => grouping.assign([id], undefined),
          partOf?.said,
        ).then(({ error }) => {
          if (error !== undefined)
            tellListFailure(
              `The chat was not taken out of its group: ${groupErrorText(error)}`,
            )
        }),
      edit: (over, { name, icon, color }) => {
        const { id, position, revision } = over
        return grouping.save(
          {
            id,
            name,
            ...(icon ? { icon } : {}),
            ...(color ? { color } : {}),
            position,
            revision,
          },
          [],
          over,
        )
      },
      move: (id, targetId, place) => {
        tellListFailure(null)
        for (const { group, position } of chatGroupPlaces(
          known(),
          id,
          targetId,
          place,
        ))
          void grouping
            .save({ ...group, position }, [], group)
            .then(({ error }) => {
              if (error !== undefined)
                tellListFailure(
                  `“${group.name}” was not moved: ${groupErrorText(error)}`,
                )
            })
      },
      ungroup: (group, keyboard) => {
        tellListFailure(null)
        const removed = grouping.remove(group)
        const takeBack = offerUndo({
          kind: `ungroup:${group.id}`,
          focus: keyboard,
          summary: () => `“${group.name}” ungrouped`,
          // Whole: its members are known once it is gone, or some of them when
          // that failed halfway.
          undo: () =>
            void removed.then(({ members }) => {
              const back = members.filter((id) => {
                const chat = latest.current.find((c) => c.id === id)
                if (!chat?.chatGroup) return true
                if (chat.chatGroup.id !== group.id)
                  tellStayed(chat.title, whereNow(chat.chatGroup))
                return false
              })
              if (back.length > 0) void bringInto(back, group).then(notUndone)
            }),
        })
        void removed.then(({ error, members }) => {
          // Another device did it first.
          if (error === undefined || isGroupGone(error)) return
          if (members.length === 0) takeBack()
          tellListFailure(
            members.length === 0
              ? `“${group.name}” was not ungrouped: ${groupErrorText(error)}`
              : `“${group.name}” still has some of its chats: ${groupErrorText(error)}`,
          )
        })
      },
    }
    return actions
  }, [grouping])
}
