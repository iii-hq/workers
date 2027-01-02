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

/** One chat, or several in one go. */
type Chats = string | readonly string[]
const listOf = (chats: Chats) => (typeof chats === 'string' ? [chats] : chats)

/** What the list does with groups, with a few seconds to take it back. */
export interface GroupActions {
  available: boolean
  /** Put chats into a group; `error` when that didn't work. */
  join: (chats: Chats, group: ChatGroup) => Promise<{ error?: unknown }>
  /** The same with a group that is new. */
  create: (chats: Chats, look: ChatGroupLook) => Promise<{ error?: unknown }>
  /** `partOf`: the undo that takes this back too, and what it says. */
  leave: (
    chats: Chats,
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
     * where the chats are after it: an undo goes back only from there.
     */
    const move = async (
      ids: readonly string[],
      to: string | undefined,
      kind: string,
      done: string,
      focus: boolean | undefined,
      run: () => Promise<{ error?: unknown }>,
      /** In place of `done`, for one of several steps. */
      said?: string,
    ) => {
      tellListFailure(null)
      const before = new Map(ids.map((id) => [id, groupOf(id)]))
      const undo = (id: string) => {
        const old = before.get(id)
        const chat = latest.current.find((c) => c.id === id)
        const now = chat?.chatGroup
        // Gone, or back already.
        if (!chat || now?.id === old?.id) return
        if (now?.id !== to) {
          tellStayed(chat.title, whereNow(now))
          return
        }
        void (
          old ? bringInto([id], old) : grouping.assign([id], undefined)
        ).then(notUndone)
      }
      const offers = ids.map((id) =>
        offerUndo({
          kind,
          focus,
          summary: (count) => said ?? chats(count, done),
          undo: () => undo(id),
        }),
      )
      const result = await run()
      if (result.error !== undefined) for (const takeBack of offers) takeBack()
      return result
    }

    const actions: GroupActions = {
      available: grouping.available,
      list: grouping.list,
      join: (chats, group) =>
        move(
          listOf(chats),
          group.id,
          `join-group:${group.id}`,
          `added to “${group.name}”`,
          false,
          () => bringInto(listOf(chats), group),
        ),
      create: (chats, look) => {
        // A new group goes on top, as the engine would put it.
        const position = (known()[0]?.position ?? 1) - 1
        const group = { ...look, id: mintId('grp_'), position, revision: 0 }
        return move(
          listOf(chats),
          group.id,
          `join-group:${group.id}`,
          `added to “${look.name}”`,
          false,
          () => bringInto(listOf(chats), group),
        )
      },
      leave: (list, keyboard, partOf) =>
        void move(
          listOf(list),
          undefined,
          partOf?.kind ?? 'leave-group',
          'taken out of the group',
          keyboard,
          () => grouping.assign(listOf(list), undefined),
          partOf?.said,
        ).then(({ error }) => {
          if (error !== undefined)
            tellListFailure(
              `${listOf(list).length === 1 ? 'The chat was not taken out of its group' : 'The chats were not taken out of their groups'}: ${groupErrorText(error)}`,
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
